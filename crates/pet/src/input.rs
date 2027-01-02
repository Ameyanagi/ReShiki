//! Packed, independent neighborhoods and the Cartesian chain rule.
mod repeat;

use crate::{
    Frame, Point,
    graph::{CUTOFF, Graph},
    program::{EDGE, HEADS, MAX_WORDS, NODE},
};
use std::borrow::Cow;

pub(super) struct Composition {
    pub species: [i32; 95],
    pub baseline: [f32; 89],
    pub scale: f32,
}

pub(super) struct Input {
    pub nodes: Vec<u32>,
    pub edges: Vec<[f32; 4]>,
    pub neighbors: Vec<u32>,
    // Each unordered periodic pair has two distinct directed edges, even
    // for images of the same atom. The inverse index encodes 2 * pair + side.
    pub pairs: Vec<[u32; 2]>,
    pub directions: Vec<u32>,
    // Per token: center index, first neighbor token, token count including
    // center, and start of the 8 square matrices for this neighborhood.
    pub tokens: Vec<[u32; 4]>,
    pub cutoff: Vec<f32>,
    pub scores: usize,
    spans: Vec<Span>,
}

struct Span {
    nodes: std::ops::Range<usize>,
    edges: std::ops::Range<usize>,
    cell: [[f64; 3]; 3],
}

pub(super) struct Readback<'a> {
    pub node: Cow<'a, [f32]>,
    pub edge: Cow<'a, [f32]>,
    pub vector_grad: Cow<'a, [f32]>,
    pub log_cutoff_grad: Cow<'a, [f32]>,
}

const WIDTH: f32 = 0.2;
const INNER: f32 = CUTOFF as f32 - WIDTH;
const GPA: f64 = 160.217_662_08;

fn neighborhood(
    tokens: &mut Vec<[u32; 4]>,
    scores: &mut usize,
    center: usize,
    first_edge: usize,
    degree: usize,
) {
    let width = degree + 1;
    let meta = [
        center as u32,
        first_edge as u32,
        width as u32,
        *scores as u32,
    ];
    *scores += width * width * HEADS;
    tokens[center] = meta;
    tokens.extend(std::iter::repeat_n(meta, degree));
}

fn pair(pairs: &mut Vec<[u32; 2]>, directions: &mut [u32], a: usize, b: usize) {
    directions[a] = 2 * pairs.len() as u32;
    directions[b] = directions[a] + 1;
    pairs.push([a as u32, b as u32]);
}

impl Input {
    pub fn new(frames: &[Frame<'_>], composition: &Composition) -> Result<Self, String> {
        let n: usize = frames.iter().map(|x| x.numbers.len()).sum();
        if n > MAX_WORDS / (4 * NODE) {
            return Err("Too many atoms for the PET workspace. Use a smaller batch.".into());
        }
        let mut nodes = Vec::with_capacity(n);
        let mut edges = Vec::new();
        let mut neighbors = Vec::new();
        let mut pairs = Vec::new();
        let mut directions = Vec::new();
        let mut tokens = vec![[0; 4]; n];
        let mut cutoff = vec![1.; n];
        let mut scores = 0usize;
        let mut spans = Vec::with_capacity(frames.len());
        for frame in frames {
            if frame.numbers.is_empty() || frame.numbers.len() != frame.positions.len() {
                return Err(
                    "PET needs one atomic number per position and at least one atom".into(),
                );
            }
            let first_node = nodes.len();
            for &z in frame.numbers {
                let Some(&id) = composition.species.get(z as usize).filter(|&&v| v >= 0) else {
                    return Err(format!("unsupported PET atomic number {z}"));
                };
                nodes.push(id as u32);
            }
            let graph = Graph::new(frame.positions, frame.cell)?;
            let first_edge = edges.len();
            if first_edge + graph.vectors.len() > MAX_WORDS / (4 * EDGE) {
                return Err(
                    "Too many neighbors for the PET workspace. Use a smaller batch.".into(),
                );
            }
            for (i, pair) in graph.offsets.windows(2).enumerate() {
                neighborhood(
                    &mut tokens,
                    &mut scores,
                    first_node + i,
                    n + first_edge + pair[0] as usize,
                    (pair[1] - pair[0]) as usize,
                );
                if scores > u32::MAX as usize {
                    return Err("PET attention graph is too large for one calculation".into());
                }
            }
            for [x, y, z] in graph.vectors {
                let r = (x * x + y * y + z * z).sqrt();
                // A full lattice translation of the same site can leave a
                // tiny residual after subtracting the periodic image.
                if r < 1e-6 {
                    return Err("PET requires distinct atomic positions".into());
                }
                edges.push([x, y, z, r]);
                let a = ((r - INNER) / WIDTH).clamp(0., 1.) * std::f32::consts::PI;
                cutoff.push(0.5 * (1. + a.cos()));
            }
            neighbors.extend(graph.neighbors.iter().map(|&j| first_node as u32 + j));
            directions.resize(edges.len(), 0);
            for (i, &r) in graph.reverse.iter().enumerate() {
                if i < r as usize {
                    let a = first_edge + i;
                    let b = first_edge + r as usize;
                    pair(&mut pairs, &mut directions, a, b);
                }
            }
            spans.push(Span {
                nodes: first_node..nodes.len(),
                edges: first_edge..edges.len(),
                cell: frame.cell,
            });
        }
        Ok(Self {
            nodes,
            edges,
            neighbors,
            pairs,
            directions,
            tokens,
            cutoff,
            scores,
            spans,
        })
    }

    pub fn energies(&self, c: &Composition, result: &Readback<'_>) -> Result<Vec<f64>, String> {
        self.spans
            .iter()
            .map(|span| self.energy(c, result, span))
            .collect()
    }

    fn energy(&self, c: &Composition, result: &Readback<'_>, span: &Span) -> Result<f64, String> {
        // Sum in f64. The baseline is independent of positions and strain.
        let mut energy = 0.;
        for i in span.nodes.clone() {
            let [_, start, len, _] = self.tokens[i];
            let mut value = result.node[i] as f64;
            for t in start..(start + len - 1) {
                value += result.edge[t as usize - self.nodes.len()] as f64
                    * self.cutoff[t as usize] as f64;
            }
            energy += value * c.scale as f64 + c.baseline[self.nodes[i] as usize] as f64;
        }
        if !energy.is_finite() {
            return Err("non-finite PET energy".into());
        }
        Ok(energy)
    }

    pub fn points(&self, c: &Composition, result: &Readback<'_>) -> Result<Vec<Point>, String> {
        self.spans
            .iter()
            .map(|span| {
                let energy_ev = self.energy(c, result, span)?;
                let n = self.nodes.len();
                let mut forces = vec![[0.; 3]; span.nodes.len()];
                let mut stress = [[0.; 3]; 3];
                for e in span.edges.clone() {
                    let [x, y, z, r] = self.edges[e];
                    let i = self.tokens[n + e][0] as usize - span.nodes.start;
                    let j = self.neighbors[e] as usize - span.nodes.start;
                    let v = [x as f64, y as f64, z as f64];
                    let dv = &result.vector_grad[4 * e..4 * e + 4];
                    let mut radial = dv[3] as f64;
                    // f(r) enters twice: as log(f) in all attention heads and as a
                    // multiplier in the final edge readout. Excluded keys have p=0.
                    let f = self.cutoff[n + e];
                    if r > INNER {
                        let a = (r - INNER) / WIDTH * std::f32::consts::PI;
                        let df = (-0.5 * std::f32::consts::PI / WIDTH) * a.sin();
                        // The cosine may round to zero just inside the cutoff. The
                        // attention key is then masked, but the edge readout still
                        // differentiates the cosine, whose slope is nonzero.
                        radial += df as f64 * result.edge[e] as f64;
                        if f > 0. {
                            radial += df as f64 * result.log_cutoff_grad[e] as f64 / f as f64;
                        }
                    }
                    for b in 0..3 {
                        let g = c.scale as f64 * (dv[b] as f64 + radial * v[b] / r as f64);
                        if i != j {
                            forces[i][b] += g;
                            forces[j][b] -= g;
                        }
                        // dE/d(strain): displace both the sites and periodic images.
                        // A self-image contributes here even though its forces cancel.
                        for a in 0..3 {
                            stress[a][b] += v[a] * g;
                        }
                    }
                }
                let [[a, b, d], [e, f, g], [h, i, j]] = span.cell;
                let volume =
                    (a * (f * j - g * i) - b * (e * j - g * h) + d * (e * i - f * h)).abs();
                let stress_gpa: [[f64; 3]; 3] = std::array::from_fn(|a| {
                    std::array::from_fn(|b| 0.5 * GPA * (stress[a][b] + stress[b][a]) / volume)
                });
                if !forces
                    .iter()
                    .chain(&stress_gpa)
                    .flatten()
                    .all(|v| v.is_finite())
                {
                    return Err("non-finite PET forces or stress".into());
                }
                Ok(Point {
                    energy_ev,
                    forces_ev_per_ang: forces,
                    stress_gpa,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_coincident_sites_across_a_periodic_face() {
        let composition = Composition {
            species: [0; 95],
            baseline: [0.; 89],
            scale: 1.,
        };
        let cell = [[4., 0., 0.], [0., 10., 0.], [0., 0., 10.]];
        for origin in [0., 0.1] {
            let frame = Frame {
                numbers: &[29, 29],
                positions: &[[origin, 0., 0.], [origin + 4., 0., 0.]],
                cell,
            };
            let error = Input::new(&[frame], &composition).err().unwrap();
            assert_eq!(error, "PET requires distinct atomic positions");
        }
    }
}
