//! Views of an irregular or nonplanar core. A small spring model supplies
//! only drawing candidates: its depths are never molecular coordinates.
//! The embedding sees connectivity and sizes, not the atom identities.
use super::{Point, Positions, arms, heading, polar};
use std::f32::consts::PI;

struct Node<'a> {
    id: u64,
    neighbors: Vec<usize>,
    tail: Option<&'a arms::Arm>,
    ligands: &'a [arms::Arm],
}

type Vector = [f32; 3];

/// Separate adjacent sites and spread unconnected pairs over a sphere.
/// Deterministic starts give the same search budget on native and Web.
fn embed(nodes: &[Node<'_>], start: usize) -> Option<Vec<Vector>> {
    let count = nodes.len();
    let mut xyz: Vec<_> = (0..count)
        .map(|i| {
            let z = (2. * ((i + start) % count) as f32 + 1.) / count as f32 - 1.;
            let (s, c) = (i as f32 * 2.4 + start as f32 * i.pow(2) as f32).sin_cos();
            let r = (1. - z * z).sqrt();
            [r * c, r * s, z]
        })
        .collect();
    let mut gradient = vec![[0.; 3]; count];
    for _ in 0..120 {
        gradient.fill([0.; 3]);
        for (i, a) in xyz.iter().enumerate() {
            for (j, b) in xyz.iter().enumerate().skip(i + 1) {
                let length = a
                    .iter()
                    .zip(b)
                    .map(|(a, b)| (a - b) * (a - b))
                    .sum::<f32>()
                    .sqrt()
                    .max(0.001);
                let delta = if nodes.get(i)?.neighbors.contains(&j) {
                    1. - length
                } else {
                    0.42 * (1.45 - length).max(0.) + 0.025 / length
                };
                for (k, (a, b)) in a.iter().zip(b).enumerate() {
                    let shift = (a - b) * delta / length;
                    *gradient.get_mut(i)?.get_mut(k)? += shift;
                    *gradient.get_mut(j)?.get_mut(k)? -= shift;
                }
            }
        }
        for (p, g) in xyz.iter_mut().zip(&gradient) {
            for (x, dx) in p.iter_mut().zip(g) {
                *x += dx * 0.088;
            }
        }
    }
    Some(xyz)
}

fn project(
    nodes: &[Node<'_>],
    xyz: &[Vector],
    i: usize,
    exterior: bool,
) -> Option<(f32, Positions)> {
    // Equal area directions on a hemisphere. A view from the other side
    // would only mirror the drawing.
    let height = (i as f32 + 0.5) / 36.;
    let (sin, cos) = (2.4 * i as f32).sin_cos();
    let rise = (1. - height * height).sqrt();
    let mut points: Vec<_> = xyz
        .iter()
        .map(|&[x, y, z]| Point::new(x * cos + y * sin, (y * cos - x * sin) * height + z * rise))
        .collect();
    if exterior {
        // A tilted cage may put a terminal ligand behind an entire
        // face. Keep the angular order of this view but put the sites
        // carrying ligands on the perimeter. Shared donors stay inside.
        let mut outside: Vec<_> = nodes
            .iter()
            .zip(&points)
            .enumerate()
            .filter(|(_, (n, _))| !n.ligands.is_empty())
            .map(|(i, (_, &p))| (heading(Point::default(), p), i))
            .collect();
        if outside.len() < 3 {
            return None;
        }
        outside.sort_by(|a, b| a.0.total_cmp(&b.0));
        let step = 2. * PI / outside.len() as f32;
        let radius = 1.5 / (2. * (step / 2.).sin());
        for (i, &(_, j)) in outside.iter().enumerate() {
            *points.get_mut(j)? = polar(Point::default(), radius, step * i as f32);
        }
        for (i, node) in nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.ligands.is_empty())
        {
            let mut mid = Point::default();
            let mut count = 0.;
            for &j in &node.neighbors {
                if !nodes.get(j)?.ligands.is_empty() {
                    count += 1.;
                    mid = mid.lerp(*points.get(j)?, 1. / count);
                }
            }
            if count > 0. {
                *points.get_mut(i)? = mid.lerp(*points.get(i)?, 0.16);
            }
        }
    }
    let mut shortest = f32::INFINITY;
    let mut clearance = f32::INFINITY;
    for (i, &p) in points.iter().enumerate() {
        for (j, &q) in points.iter().enumerate().skip(i + 1) {
            shortest = shortest.min(p.distance(q));
            if !nodes.get(i)?.neighbors.contains(&j) {
                continue;
            }
            for (k, &r) in points.iter().enumerate() {
                if i != k && j != k {
                    clearance = clearance.min(crate::graphics::segment_distance(r, p, q));
                }
            }
        }
    }
    if shortest < 0.15 || clearance < 0.035 {
        return None;
    }
    let scale = (1.85 / shortest).max(0.85 / clearance).clamp(2.8, 4.65);
    for p in &mut points {
        p.x *= scale;
        p.y *= scale;
    }
    // A tilted view can hide a vertex under an unrelated stroke.
    // Open small gaps in the projection while keeping the 3D seed.
    let initial = points.clone();
    for _ in 0..14 {
        let mut next = points.clone();
        for (j, &p) in points.iter().enumerate() {
            let mut target = p.lerp(*initial.get(j)?, 0.06);
            for (k, &q) in points.iter().enumerate() {
                if j == k {
                    continue;
                }
                let d = p.distance(q);
                if d < 1.75 {
                    target = target.offset(
                        (p.x - q.x) * (1.75 / d.max(0.001) - 1.) * 0.24,
                        (p.y - q.y) * (1.75 / d.max(0.001) - 1.) * 0.24,
                    );
                }
                for &l in &nodes.get(k)?.neighbors {
                    if j == l || k >= l {
                        continue;
                    }
                    let r = *points.get(l)?;
                    let (x, y) = (r.x - q.x, r.y - q.y);
                    let along = ((p.x - q.x) * x + (p.y - q.y) * y) / (x * x + y * y).max(1e-5);
                    if !(0.0..1.0).contains(&along) {
                        continue;
                    }
                    let foot = q.lerp(r, along);
                    let sep = p.distance(foot).max(0.001);
                    if sep < 0.91 {
                        let gain = (0.91 / sep - 1.) * 0.62;
                        target = target.offset((p.x - foot.x) * gain, (p.y - foot.y) * gain);
                    }
                }
            }
            *next.get_mut(j)? = target;
        }
        points = next;
    }
    // The forces fix relative distances, not the location of the origin.
    // Centre the relaxed projection before finding the outward directions.
    let mut origin = Point::default();
    for (j, p) in points.iter().enumerate() {
        origin = origin.lerp(*p, 1. / (j + 1) as f32);
    }
    for p in &mut points {
        *p = p.offset(-origin.x, -origin.y);
    }
    let mut drawing = Positions::new();
    for (node, &p) in nodes.iter().zip(&points) {
        drawing.insert(node.id, p);
        let rays = node
            .neighbors
            .iter()
            .map(|&j| Some(heading(p, *points.get(j)?)))
            .collect::<Option<Vec<_>>>()?;
        let out = heading(Point::default(), p);
        if let Some(tail) = node.tail {
            let mut best = None;
            let mut room = f32::NEG_INFINITY;
            for step in 0..24 {
                let angle = out + (step as f32 * PI / 12.);
                let tip = polar(p, tail.extent().max(1.), angle);
                let mut space = 2.0_f32;
                for (j, q) in points.iter().enumerate() {
                    if *q != p {
                        space = space.min(crate::graphics::segment_distance(*q, p, tip));
                    }
                    for &k in &nodes.get(j)?.neighbors {
                        space =
                            space.min(crate::graphics::segment_distance(tip, *q, *points.get(k)?));
                    }
                }
                space += 0.4 * (out - angle).cos();
                if space > room {
                    room = space;
                    best = Some(angle);
                }
            }
            tail.draw(&mut drawing, p, best?)?;
        }
        let exterior = rays.iter().all(|r| (r - out).cos() < 0.2).then_some(out);
        arms::place(&mut drawing, p, rays, exterior, node.ligands, 1., false)?;
    }
    Some((scale, drawing))
}

pub(super) fn views(layout: &super::Scaffold<'_>, mut ids: Vec<u64>) -> Option<Positions> {
    let doc = layout.doc;
    let ranks = &layout.ranks;
    let center = layout.center;
    if ids.len() > 24 {
        return None;
    }
    ids.sort_by_key(|id| ranks.get(id));
    let mut nodes = Vec::new();
    for &id in &ids {
        let neighbors = ids
            .iter()
            .enumerate()
            .filter(|(_, j)| doc.bond_between(id, **j).is_some())
            .map(|(i, _)| i)
            .collect();
        nodes.push(Node {
            id,
            neighbors,
            tail: layout.tails.get(&id),
            ligands: layout.arms.get(&id).map_or(&[], Vec::as_slice),
        });
    }
    let length = doc.drawing_style.bond_length_world;
    let view = crate::scene::label_view(doc);
    let core: std::collections::HashSet<_> = ids.into_iter().collect();
    let mut candidates = Vec::new();
    for start in 0..3 {
        let xyz = embed(&nodes, start)?;
        let views = (0..36)
            .map(|i| (i, false))
            .chain((0..36).step_by(6).map(|i| (i, true)));
        for (angle, exterior) in views {
            let Some((scale, mut drawing)) = project(&nodes, &xyz, angle, exterior) else {
                continue;
            };
            if drawing.len() != doc.atoms.len() {
                continue;
            }
            for p in drawing.values_mut() {
                *p = center.offset(p.x * length, p.y * length);
            }
            let (overlap, accidental, internal) =
                super::super::super::conflicts(&view, &drawing, |ids| {
                    ids.iter().all(|id| core.contains(id))
                });
            let mut tight = 0;
            for b in &view.bonds {
                let (Some(&p), Some(&q)) = (drawing.get(&b.a), drawing.get(&b.b)) else {
                    continue;
                };
                for a in &view.atoms {
                    if a.id == b.a || a.id == b.b {
                        continue;
                    }
                    let Some(&r) = drawing.get(&a.id) else {
                        continue;
                    };
                    let limit = if a.element == "C" && a.display.carbons.is_none() {
                        0.34
                    } else {
                        0.74
                    };
                    if crate::graphics::segment_distance(r, p, q) < limit * length {
                        tight += 1;
                    }
                }
            }
            let score = (overlap, accidental, tight, internal, (scale * 100.) as u32);
            let pos = candidates.partition_point(|(s, _)| *s <= score);
            if pos < 4 {
                candidates.insert(pos, (score, drawing));
                candidates.truncate(4);
            }
        }
    }
    // Only the most promising views pay for real text and bond bounds.
    candidates
        .into_iter()
        .filter_map(|(score, points)| Some(((layout.quality(&points)?, score), points)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, points)| points)
}
