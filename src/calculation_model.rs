//! Stage, align and apply a model produced for a calculation.

use crate::document::Document;
use crate::models3d::{self, Display};

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[doc(hidden)]
pub mod refine;

#[doc(hidden)]
pub mod stages;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
#[doc(hidden)]
mod start;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub use start::{Progress, Start, StartError, start};

/// Lowercase element name used in model build notes and failures.
pub fn element_name(symbol: &str) -> String {
    crate::naming::element_name(symbol)
        .unwrap_or_else(|| if symbol == "*" { "wildcard" } else { symbol }.into())
        .to_lowercase()
}

/// A build note as a saved model note may be: one line of at most 512 bytes.
pub fn model_note(note: &str) -> String {
    let mut note: String = note
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if note.len() > 512 {
        let mut end = 509;
        while !note.is_char_boundary(end) {
            end -= 1;
        }
        note.truncate(end);
        note.push('…');
    }
    note
}

/// Whether `atom` is in a 2→2 search's encounter complex, a model a
/// reaction species never runs in.
pub fn in_encounter_complex(doc: &Document, atom: u64) -> bool {
    doc.models
        .iter()
        .any(|model| model.encounter.is_some() && model.linked_atoms.contains(&atom))
}

/// A generated model and the models it can replace when its result is stored.
pub struct CalculationModel {
    model: models3d::Model3d,
    previous: Vec<models3d::Model3d>,
    target: Option<usize>,
}

impl CalculationModel {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn notes(&self) -> &[String] {
        &self.model.notes
    }

    pub fn new(doc: &Document, mut model: models3d::Model3d, target: Option<usize>) -> Self {
        let mut previous = Vec::new();
        let mut position = None;
        for (index, old) in doc.models.iter().enumerate() {
            if models_overlap(&model, old) {
                if target == Some(index) {
                    position = Some(previous.len());
                }
                previous.push(old.clone());
            }
        }
        if let Some(index) = target {
            prepare_replacement(doc, index, &mut model);
        }
        Self {
            model,
            previous,
            target: position,
        }
    }

    pub fn model(&self) -> &models3d::Model3d {
        &self.model
    }

    /// Whether applying this model of one part of a 2→2 search's encounter
    /// complex, such as one reactant, would remove the complex.
    pub fn replaces_encounter(&self) -> bool {
        self.previous.iter().any(|old| {
            old.encounter.is_some() && old.linked_atoms.iter().any(|&id| !self.model.contains(id))
        })
    }

    pub fn apply(&self, doc: &mut Document) -> bool {
        let mut affected = doc
            .models
            .iter()
            .enumerate()
            .filter(|(_, old)| models_overlap(&self.model, old));
        if !affected.clone().map(|(_, old)| old).eq(&self.previous) {
            return false;
        }
        let index = self
            .target
            .and_then(|target| affected.nth(target).map(|(i, _)| i - target));
        doc.models.retain(|old| !models_overlap(&self.model, old));
        let index = index.unwrap_or(doc.models.len());
        doc.models.insert(index, self.model.clone());
        if self.previous.is_empty() && self.model.display == Display::Both {
            models3d::set_display(doc, index, Display::Both);
        }
        models3d::require_version(doc);
        true
    }
}

pub fn models_overlap(model: &models3d::Model3d, old: &models3d::Model3d) -> bool {
    model.linked_atoms.iter().any(|id| old.contains(*id))
}

pub fn prepare_replacement(doc: &Document, index: usize, model: &mut models3d::Model3d) -> bool {
    let Some(old) = doc.models.get(index) else {
        return false;
    };
    align_conformer(model, old, &old.linked_ids(doc));
    model.display = old.display;
    model.rotation = old.rotation;
    model.offset = old.offset;
    model.manual_frame = old.manual_frame;
    model.size = old.size;
    model.style = old.style;
    model.look = old.look;
    model.show_hydrogens = old.show_hydrogens;
    model.labels = old.labels;
    model.depth_fade = old.depth_fade;
    model.perspective = old.perspective;
    model.copy_opacity = old.copy_opacity;
    model.background = old.background;
    model.layout = old.layout;
    model.drawn = models3d::Drawn::combined(
        doc,
        model,
        std::iter::once(old).chain(
            doc.models
                .iter()
                .enumerate()
                .filter(|(i, other)| *i != index && models_overlap(model, other))
                .map(|(_, other)| other),
        ),
    );
    if old.linked_ids(doc) != model.linked_ids(doc)
        && let Some(origin) = models3d::frame_origin(doc, old)
        && let Some(now) = models3d::frame_origin(doc, model)
    {
        model.offset = model.offset.offset(origin.x - now.x, origin.y - now.y);
    }
    true
}

/// Least-squares proper rotation from the new conformer onto the old one.
/// The 3×3 covariance SVD uses a Jacobi eigensolve of HᵀH; two independent
/// axes determine a proper rotation, while a line gets its shortest turn.
fn align_conformer(model: &mut models3d::Model3d, old: &models3d::Model3d, live: &[u64]) {
    type V = [f64; 3];
    let at = |v: V, i| v.get(i).copied().unwrap_or_default();
    let entry = |matrix: [V; 3], i, j| matrix.get(i).map_or(0., |row| at(*row, j));
    let dot = |a: V, b: V| a.into_iter().zip(b).map(|(x, y)| x * y).sum::<f64>();
    let sub = |a: V, b: V| std::array::from_fn(|i| at(a, i) - at(b, i));
    let cross = |a: V, b: V| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let unit = |a: V| {
        let n = dot(a, a).sqrt();
        a.map(|x| x / n)
    };
    let old_sources = old.geometry_sources();
    let pairs: Vec<_> = model
        .geometry_sources()
        .into_iter()
        .zip(&model.atoms)
        .filter_map(|(id, atom)| {
            let id = id.filter(|id| live.contains(id))?;
            let previous = old_sources.iter().position(|source| *source == Some(id))?;
            Some((
                atom.xyz.map(f64::from),
                old.atoms.get(previous)?.xyz.map(f64::from),
            ))
        })
        .collect();
    if pairs.is_empty() {
        return;
    }
    let mean = |side: bool| -> V {
        std::array::from_fn(|i| {
            pairs
                .iter()
                .map(|(a, b)| at(if side { *b } else { *a }, i))
                .sum::<f64>()
                / pairs.len() as f64
        })
    };
    let (from, to) = (mean(false), mean(true));
    let mut h = [[0.; 3]; 3];
    for (a, b) in &pairs {
        let (a, b) = (sub(*a, from), sub(*b, to));
        for (row, a) in h.iter_mut().zip(a) {
            for (value, b) in row.iter_mut().zip(b) {
                *value += a * b;
            }
        }
    }
    let mut eigen: [V; 3] = std::array::from_fn(|i| {
        std::array::from_fn(|j| h.iter().map(|row| at(*row, i) * at(*row, j)).sum())
    });
    let mut axes = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    for _ in 0..32 {
        let Some((p, q)) = [(0, 1), (0, 2), (1, 2)]
            .into_iter()
            .max_by(|(p, q), (r, s)| {
                entry(eigen, *p, *q)
                    .abs()
                    .total_cmp(&entry(eigen, *r, *s).abs())
            })
        else {
            break;
        };
        if entry(eigen, p, q).abs() <= 1e-14 * (eigen[0][0] + eigen[1][1] + eigen[2][2]).max(1e-30)
        {
            break;
        }
        let angle = 0.5 * (2. * entry(eigen, p, q)).atan2(entry(eigen, q, q) - entry(eigen, p, p));
        let (s, c) = angle.sin_cos();
        let turn = |row: &mut V| {
            let (a, b) = (at(*row, p), at(*row, q));
            if let Some(value) = row.get_mut(p) {
                *value = c * a - s * b;
            }
            if let Some(value) = row.get_mut(q) {
                *value = s * a + c * b;
            }
        };
        for row in &mut eigen {
            turn(row);
        }
        let Some((a, b)) = eigen.get(p).copied().zip(eigen.get(q).copied()) else {
            break;
        };
        if let Some(row) = eigen.get_mut(p) {
            *row = std::array::from_fn(|j| c * at(a, j) - s * at(b, j));
        }
        if let Some(row) = eigen.get_mut(q) {
            *row = std::array::from_fn(|j| s * at(a, j) + c * at(b, j));
        }
        for row in &mut axes {
            turn(row);
        }
    }
    let mut order = [0, 1, 2];
    order.sort_by(|i, j| entry(eigen, *j, *j).total_cmp(&entry(eigen, *i, *i)));
    let mut rotation = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
    if entry(eigen, order[0], order[0]) > 1e-20 {
        let v0 = axes.map(|row| at(row, order[0]));
        let u0 = unit(h.map(|row| dot(row, v0)));
        if entry(eigen, order[1], order[1]) > 1e-12 * entry(eigen, order[0], order[0]) {
            let v1 = axes.map(|row| at(row, order[1]));
            let u1 = h.map(|row| dot(row, v1));
            let u1 = unit(sub(u1, u0.map(|x| x * dot(u0, u1))));
            let (u2, v2) = (cross(u0, u1), cross(v0, v1));
            rotation = std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    at(v0, i) * at(u0, j) + at(v1, i) * at(u1, j) + at(v2, i) * at(u2, j)
                })
            });
        } else {
            // One point supplies translation only. A line has no unique roll;
            // choose the shortest turn, with a stable axis for a half-turn.
            let cosine = dot(u0, v0).clamp(-1., 1.);
            let axis = cross(u0, v0);
            if cosine < -1. + 1e-10 {
                let i = (0..3)
                    .min_by(|i, j| at(u0, *i).abs().total_cmp(&at(u0, *j).abs()))
                    .unwrap_or_default();
                let axis = unit(cross(
                    u0,
                    std::array::from_fn(|j| if i == j { 1. } else { 0. }),
                ));
                rotation = std::array::from_fn(|i| {
                    std::array::from_fn(|j| {
                        2. * at(axis, i) * at(axis, j) - if i == j { 1. } else { 0. }
                    })
                });
            } else {
                let skew = [
                    [0., -axis[2], axis[1]],
                    [axis[2], 0., -axis[0]],
                    [-axis[1], axis[0], 0.],
                ];
                rotation = std::array::from_fn(|i| {
                    std::array::from_fn(|j| {
                        (if i == j { 1. } else { 0. })
                            + entry(skew, i, j)
                            + (0..3)
                                .map(|k| entry(skew, i, k) * entry(skew, k, j))
                                .sum::<f64>()
                                / (1. + cosine)
                    })
                });
            }
        }
    }
    let place = |xyz: [f32; 3]| {
        let xyz = sub(xyz.map(f64::from), from);
        std::array::from_fn(|i| {
            (rotation.get(i).map_or(0., |row| dot(*row, xyz)) + at(to, i)) as f32
        })
    };
    for atom in &mut model.atoms {
        atom.xyz = place(atom.xyz);
    }
    for hydrogen in &mut model.hydrogens {
        hydrogen.xyz = place(hydrogen.xyz);
    }
}

/// Whether the 3D model of the frame atoms `atoms` is at `positions` (Å).
pub fn model_shows(doc: &Document, atoms: &[Option<u64>], positions: &[[f64; 3]]) -> bool {
    let Some(atom) = atoms.iter().flatten().next() else {
        return false;
    };
    doc.models
        .iter()
        .find(|m| m.linked_atoms.contains(atom))
        .is_some_and(|model| model_matches(model, atoms, positions))
}

/// Whether this model has the given frame atom order and positions.
pub fn model_matches(
    model: &models3d::Model3d,
    atoms: &[Option<u64>],
    positions: &[[f64; 3]],
) -> bool {
    atoms.len() == positions.len()
        && model.frame_sources() == atoms
        && model
            .frame_positions()
            .into_iter()
            .eq(positions.iter().map(|p| p.map(|x| x as f32)))
}

#[cfg(test)]
mod tests;
