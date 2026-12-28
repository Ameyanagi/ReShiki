//! Last resort for cages and multidentate ligands that cannot be split
//! into independently movable arms. Work in bond units. Springs between
//! neighbours and across angles keep the skeleton together while separating
//! labels, coincident sites, and atoms lying on unrelated strokes.
use super::{Positions, turns};
use crate::document::{Document, Point};
use std::collections::HashMap;

struct Spring {
    a: usize,
    b: usize,
    length: f32,
    stiffness: f32,
}

fn push(forces: &mut [Point], id: usize, x: f32, y: f32) -> Option<()> {
    let f = forces.get_mut(id)?;
    f.x += x;
    f.y += y;
    Some(())
}

fn repel(a: Point, b: Point, distance: f32, target: f32, seed: usize) -> Point {
    if distance < 0.0001 {
        // Coincident branches have no separation vector. Give each pair
        // a deterministic initial direction, independent of iteration order.
        let (s, c) = (seed as f32 * 2.4).sin_cos();
        return Point::new(c * target, s * target);
    }
    let strength = (target - distance) / distance;
    Point::new((a.x - b.x) * strength, (a.y - b.y) * strength)
}

// Traverse each donor's covalent neighbours without going through the metal.
// Start at one end of the ligand, stepping to the nearest unplaced donor.
fn seed(links: &[Vec<usize>], metal: usize, angle: f32) -> Option<Vec<Point>> {
    let donors = links.get(metal)?;
    let mut rows = Vec::new();
    for &root in donors {
        let mut distance = vec![usize::MAX; links.len()];
        *distance.get_mut(root)? = 0;
        let mut queue = std::collections::VecDeque::from([root]);
        while let Some(i) = queue.pop_front() {
            let steps = distance.get(i)? + 1;
            for &j in links.get(i)? {
                if j != metal && *distance.get(j)? == usize::MAX {
                    *distance.get_mut(j)? = steps;
                    queue.push_back(j);
                }
            }
        }
        rows.push((root, distance));
    }
    let mut first = rows
        .iter()
        .enumerate()
        .max_by_key(|(_, (_, ds))| donors.iter().filter_map(|&i| ds.get(i)).sum::<usize>())?
        .0;
    let mut pts = vec![Point::default(); links.len()];
    for i in 0..rows.len() {
        rows.swap(i, first);
        let (donor, ds) = rows.get(i)?;
        let axis = angle + (i as f32 / (rows.len() - 1) as f32 - 0.5) * std::f32::consts::FRAC_PI_2;
        *pts.get_mut(*donor)? = super::polar(Point::default(), 3., axis);
        if let Some((next, _)) = rows
            .iter()
            .enumerate()
            .skip(i + 1)
            .min_by_key(|(_, (id, _))| ds.get(*id))
        {
            first = next;
        }
    }
    for i in 0..pts.len() {
        if i == metal || donors.contains(&i) {
            continue;
        }
        let mut mean = Point::default();
        let mut depth = usize::MAX;
        for (donor, ds) in &rows {
            let d = *ds.get(i)?;
            depth = depth.min(d);
            let p = pts.get(*donor)?;
            let weight = 0.3_f32.powi(d as i32);
            mean = mean.offset(weight * p.x, weight * p.y);
        }
        *pts.get_mut(i)? = super::polar(
            Point::default(),
            3. + 1.2 * depth as f32,
            mean.y.atan2(mean.x),
        );
    }
    Some(pts)
}

pub(super) fn place(doc: &Document, view: &Document, sector: Option<f32>) -> Option<Positions> {
    let open = sector.is_some();
    let mut metals = doc
        .atoms
        .iter()
        .enumerate()
        .filter(|(_, a)| crate::joining::coordination_metal(a));
    let (metal, center) = metals.next()?;
    if metals.next().is_some()
        || doc.bonds.iter().any(|b| b.order == 0)
        || doc
            .bonds
            .iter()
            .filter(|b| b.a == center.id || b.b == center.id)
            .count()
            < if open { 2 } else { 3 }
    {
        return None;
    }
    let ids: HashMap<_, _> = doc
        .atoms
        .iter()
        .enumerate()
        .map(|(i, a)| (a.id, i))
        .collect();
    let base: Positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    let length = doc.drawing_style.bond_length_world;
    let origin = center.position;
    // Do not move a sound macrocycle just to make its spokes longer.
    // A short contact between labels still needs room for visible ink.
    let score = |positions: &Positions| {
        let short = doc
            .bonds
            .iter()
            .filter_map(|b| {
                let id = if b.a == center.id {
                    b.b
                } else if b.b == center.id {
                    b.a
                } else {
                    return None;
                };
                (doc.atom(id)?.element != "C").then_some(positions.get(&id)?.distance(origin))
            })
            .filter(|&d| d < 1.4 * length)
            .count();
        turns::cost(view, positions) + 15 * short
    };
    let mut lowest = score(&base);
    if lowest == 0 || (open && super::faults(doc, &base) == 0) {
        return None;
    }
    let initial: Vec<_> = doc
        .atoms
        .iter()
        .map(|a| {
            Point::new(
                (a.position.x - origin.x) / length,
                (a.position.y - origin.y) / length,
            )
        })
        .collect();
    let radius: Vec<_> = doc
        .atoms
        .iter()
        .map(|a| {
            if a.element == "C" && a.charge == 0 {
                0.32
            } else if a.element.len() > 1 || a.label_h > 0 || a.charge != 0 {
                0.62
            } else {
                0.48
            }
        })
        .collect();
    // A row of explicit heteroatom, charge or hydrogen labels needs
    // space even when its nearest neighbour is a skeletal carbon.
    let crowded = radius.iter().sum::<f32>() > 0.47 * radius.len() as f32;
    let rest = |a: usize, b: usize| -> Option<f32> {
        Some((radius.get(a)? + radius.get(b)? + 0.22_f32).max(1.))
    };
    let mut links = vec![Vec::new(); initial.len()];
    let mut springs = Vec::new();
    for edge in &doc.bonds {
        let a = *ids.get(&edge.a)?;
        let b = *ids.get(&edge.b)?;
        links.get_mut(a)?.push(b);
        links.get_mut(b)?.push(a);
        let contact = a == metal || b == metal;
        let (length, stiffness) = match (open, contact) {
            (false, true) => (1.82, 0.48),
            (false, false) => (1., 1.5),
            (true, true) => (2.5, 0.05),
            (true, false) if crowded && radius.get(a)? + radius.get(b)? < 0.7 => (1., 3.5),
            (true, false) if crowded => (1.4, 0.7),
            (true, false) => (
                rest(a, b)?,
                if radius.get(a)? + radius.get(b)? < 1.0 {
                    3.1
                } else {
                    1.2
                },
            ),
        };
        springs.push(Spring {
            a,
            b,
            length,
            stiffness,
        });
    }
    // Use existing valence angles away from the centre. Degenerate angles
    // in a folded provisional layout have no shape worth preserving.
    for (i, ns) in links.iter().enumerate().filter(|(i, _)| *i != metal) {
        for (j, &a) in ns.iter().enumerate() {
            for &b in ns.iter().skip(j + 1) {
                if links.get(a)?.contains(&b) {
                    continue;
                }
                if open {
                    if a == metal || b == metal {
                        continue;
                    }
                    if crowded {
                        let (length, stiffness) =
                            if radius.get(a)? + radius.get(i)? + radius.get(b)? < 1.0 {
                                (1.65, 0.75)
                            } else {
                                (1.65 * 1.4, 0.25)
                            };
                        springs.push(Spring {
                            a,
                            b,
                            length,
                            stiffness,
                        });
                        continue;
                    }
                    let x = rest(i, a)?;
                    let y = rest(i, b)?;
                    let cos = match ns.len() {
                        2 => 0.50,
                        3 => 0.43,
                        _ => 0.08,
                    };
                    let length = (x * x + y * y + 2. * cos * x * y).sqrt();
                    springs.push(Spring {
                        a,
                        b,
                        length,
                        stiffness: if ns.len() < 4 { 0.69 } else { 0.25 },
                    });
                    continue;
                }
                let pa = *initial.get(a)?;
                let pb = *initial.get(b)?;
                let p = *initial.get(i)?;
                let span = pa.distance(pb);
                let cos = ((pa.x - p.x) * (pb.x - p.x) + (pa.y - p.y) * (pb.y - p.y))
                    / (pa.distance(p) * pb.distance(p)).max(0.001);
                let contact = a == metal || b == metal;
                let target = if contact {
                    (1. + 1.82_f32.powi(2) - 3.64 * cos.min(0.25)).sqrt()
                } else if span < 0.85 {
                    1.65
                } else {
                    (2. - 2. * cos.clamp(-1., 0.25)).sqrt()
                };
                springs.push(Spring {
                    a,
                    b,
                    length: target,
                    stiffness: if contact { 0.17 } else { 0.62 },
                });
            }
        }
    }
    let mut pts = if let Some(angle) = sector {
        seed(&links, metal, angle)?
    } else {
        initial.clone()
    };
    let mut forces = vec![Point::default(); initial.len()];
    let mut best = None;
    for step in 1..=96 {
        forces.fill(Point::default());
        for &Spring {
            a,
            b,
            length,
            stiffness,
        } in &springs
        {
            let p = *pts.get(a)?;
            let q = *pts.get(b)?;
            let d = repel(p, q, p.distance(q), length, a + 17 * b);
            push(&mut forces, a, stiffness * d.x, stiffness * d.y)?;
            push(&mut forces, b, -stiffness * d.x, -stiffness * d.y)?;
        }
        for (i, &p) in pts.iter().enumerate() {
            for (j, &q) in pts.iter().enumerate().skip(i + 1) {
                let target = radius.get(i)? + radius.get(j)? + 0.12;
                let distance = p.distance(q);
                if distance >= target || links.get(i)?.contains(&j) {
                    continue;
                }
                let d = repel(p, q, distance, target, i + 17 * j);
                push(&mut forces, i, d.x, d.y)?;
                push(&mut forces, j, -d.x, -d.y)?;
            }
        }
        for edge in springs.iter().take(doc.bonds.len()) {
            let a = *pts.get(edge.a)?;
            let b = *pts.get(edge.b)?;
            let (dx, dy) = (b.x - a.x, b.y - a.y);
            let squared = (dx * dx + dy * dy).max(0.001);
            for (i, &p) in pts.iter().enumerate() {
                if i == edge.a || i == edge.b {
                    continue;
                }
                let t = ((p.x - a.x) * dx + (p.y - a.y) * dy) / squared;
                if !(0.05..=0.95).contains(&t) {
                    continue;
                }
                let q = a.lerp(b, t);
                let distance = p.distance(q);
                let target = radius.get(i)? + if open { 0.27 } else { 0.08 };
                if distance >= target {
                    continue;
                }
                let mut d = repel(p, q, distance, target, i + 17 * edge.b);
                if open {
                    d.x *= 2.25;
                    d.y *= 2.25;
                }
                push(&mut forces, i, d.x, d.y)?;
                push(&mut forces, edge.a, (t - 1.) * d.x, (t - 1.) * d.y)?;
                push(&mut forces, edge.b, -t * d.x, -t * d.y)?;
            }
        }
        for (i, (p, f)) in pts.iter_mut().zip(&forces).enumerate() {
            if i == metal {
                continue;
            }
            let factor = 0.105 / f.x.hypot(f.y).max(1.);
            *p = p.offset(f.x * factor, f.y * factor);
        }
        if step % 24 == 0 && (!open || (step >= 72 && !crowded) || step == 96) {
            let candidate: Positions = doc
                .atoms
                .iter()
                .zip(&pts)
                .map(|(a, p)| (a.id, origin.offset(p.x * length, p.y * length)))
                .collect();
            let trial = score(&candidate);
            if trial < lowest {
                lowest = trial;
                best = Some(candidate);
                if lowest == 0 {
                    break;
                }
            }
        }
    }
    best
}
