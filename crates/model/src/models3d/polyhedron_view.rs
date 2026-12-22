//! Place one coordination shell at each displayed copy of its centre. The
//! corners are allowed to fall outside the box of cells the user requested.
use super::{
    BLACK, Document, Model3d, Outline, Polyhedra, Primitive, View, WHITE, dot, length, mix,
    polyhedra::{self, Polyhedron},
    rgb, rotate, sub, zip3,
};
use crate::{
    graphics::PathCommand,
    scene::{SurfaceFill, SurfaceGroup, SurfaceStroke},
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(super) struct Shells {
    shapes: HashMap<u64, Polyhedron>,
    sites: Vec<(usize, u64, [f32; 3])>,
    pub reach: f32,
}

impl Shells {
    pub fn new(
        doc: &Document,
        model: &Model3d,
        center: [f32; 3],
        copies: &HashMap<(u64, [i32; 3]), usize>,
        shown: &mut [bool],
        bonds: &mut Vec<(usize, usize)>,
    ) -> Option<Arc<Self>> {
        if model.polyhedra == Polyhedra::Off || copies.is_empty() {
            return None;
        }
        let cell = model.cell.as_ref()?;
        let shapes: HashMap<_, _> =
            polyhedra::geometry(doc, model, model.polyhedra_centers.as_deref())
                .into_iter()
                .map(|shell| (shell.center, shell))
                .collect();
        if shapes.is_empty() {
            return None;
        }
        let mut sites = vec![];
        let mut centers = HashSet::new();
        let mut hidden = HashSet::new();
        let mut reach = 0_f32;
        for (&(id, image), &site) in copies {
            let Some(shell) = shapes.get(&id) else {
                continue;
            };
            if !shown.get(site).copied()? {
                continue;
            }
            let shift = sub(cell.at(image.map(|v| v as f32)), center);
            sites.push((site, id, shift));
            centers.insert(site);
            for corner in &shell.corners {
                let position = zip3(corner.position, shift, |a, b| a + b);
                reach = reach.max(length(position));
                if model.polyhedra == Polyhedra::Only {
                    let offset = zip3(image, corner.image, |a, b| a + b);
                    if let Some(&index) = copies.get(&(corner.atom, offset)) {
                        hidden.insert(index);
                    }
                }
            }
        }
        // A corner shared by two shells can itself be a centre. Hide atoms
        // after collecting the whole set so traversal order cannot change it.
        if model.polyhedra == Polyhedra::Only {
            for &index in centers.iter().chain(&hidden) {
                *shown.get_mut(index)? = false;
            }
        }
        bonds.retain(|(a, b)| {
            !centers.contains(a)
                && !centers.contains(b)
                && !hidden.contains(a)
                && !hidden.contains(b)
        });
        sites.sort_unstable_by_key(|&(site, ..)| site);
        Some(Arc::new(Self {
            shapes,
            sites,
            reach,
        }))
    }

    pub fn centered_on(&self, atom: u64) -> bool {
        self.shapes.contains_key(&atom)
    }

    pub fn faces(&self, view: &View<'_>, model: &Model3d, mut paint: impl FnMut(usize, f32, Face)) {
        for &(site, id, shift) in &self.sites {
            let Some(shell) = self.shapes.get(&id) else {
                continue;
            };
            let points: Vec<_> = shell
                .corners
                .iter()
                .map(|corner| {
                    let p = rotate(model.rotation, zip3(corner.position, shift, |a, b| a + b));
                    (p, view.project(p).0)
                })
                .collect();
            for face in &shell.faces {
                let &[i, j, k, ..] = face.as_slice() else {
                    continue;
                };
                let (Some(&(a, start)), Some(&(b, _)), Some(&(c, _))) =
                    (points.get(i), points.get(j), points.get(k))
                else {
                    continue;
                };
                let normal = polyhedra::cross(sub(b, a), sub(c, a));
                // A convex solid shows only faces whose outward normals
                // point toward the eye. Fade this visible surface for copies.
                // WithAtoms deliberately shows both sides of the shell.
                let toward_eye = if view.perspective > 0. {
                    sub([0., 0., view.camera], a)
                } else {
                    [0., 0., 1.]
                };
                if model.polyhedra == Polyhedra::Only && dot(normal, toward_eye) <= 0. {
                    continue;
                }
                let light = dot(normal, [-0.35, 0.50, 0.79]) / length(normal);
                let mut depth = a[2];
                let mut path = vec![PathCommand::Move(start)];
                for &(p, screen) in face.iter().skip(1).filter_map(|&vertex| points.get(vertex)) {
                    path.push(PathCommand::Line(screen));
                    depth += p[2];
                }
                path.push(PathCommand::Close);
                paint(site, depth / face.len() as f32, Face { path, light });
            }
        }
    }
}

pub(super) struct Face {
    path: Vec<PathCommand>,
    light: f32,
}

impl Face {
    pub fn paint(self, base: [f32; 3], line: f32, mode: Polyhedra) -> Primitive {
        let shade = if self.light > 0. {
            mix(base, WHITE, 0.28 * self.light)
        } else {
            mix(base, BLACK, -0.32 * self.light)
        };
        let outline = Outline {
            color: rgb(mix(base, BLACK, 0.48)),
            width: line,
            alpha: 1.,
        };
        Primitive::Surface {
            groups: vec![SurfaceGroup {
                alpha: if mode == Polyhedra::Only { 1. } else { 0.32 },
                fills: vec![SurfaceFill {
                    region: self.path.clone(),
                    color: rgb(shade),
                    tones: vec![],
                    phase: None,
                }],
                strokes: vec![SurfaceStroke {
                    paths: self.path,
                    outline,
                    phase: None,
                }],
            }],
        }
    }
}
