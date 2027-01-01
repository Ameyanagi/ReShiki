//! Position new branches without moving any retained drawing atom.

use super::super::structure::{Bond3, add3, cross3, dot3, len3, sub3};
use super::{Camera3d, Structure};
use reshiki::document::{Bond, Document, Point};
use reshiki::models3d::Drawn;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy)]
pub(super) struct Site {
    pub offset: Point,
    pub depth: f32,
    pub xyz: [f32; 3],
}

/// Carry the editable layout across a detached send, even if the model
/// currently shows a flattened projection. Offsets use the source page's
/// bond length so a destination with a different style keeps its proportions.
pub(super) fn drawing_sites(
    doc: &Document,
    sites: impl Iterator<Item = (u64, [f32; 3])>,
    saved: Option<&Drawn>,
) -> HashMap<u64, Site> {
    let positions: HashMap<_, _> = sites.collect();
    let mut drawing = HashMap::with_capacity(positions.len());
    let mut lo = Point::new(f32::MAX, f32::MAX);
    let mut hi = Point::new(f32::MIN, f32::MIN);
    let mut z_sum = 0.0_f32;
    let mut capture = |id, p: Point, depth: f32| {
        if let Some(&xyz) = positions.get(&id) {
            lo = Point::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = Point::new(hi.x.max(p.x), hi.y.max(p.y));
            z_sum += depth;
            drawing.insert(
                id,
                Site {
                    offset: p,
                    depth,
                    xyz,
                },
            );
        }
    };
    if let Some(drawing) = saved {
        for &(id, p, depth, ..) in &drawing.atoms {
            capture(id, p, depth);
        }
    } else {
        for a in &doc.atoms {
            capture(a.id, a.position, a.depth);
        }
    }
    let length = doc.drawing_style.bond_length_world;
    let z_center = if drawing.is_empty() {
        0.0
    } else {
        z_sum / drawing.len() as f32
    };
    for site in drawing.values_mut() {
        let center = lo.lerp(hi, 0.5);
        let p = site.offset;
        site.offset = Point::new((p.x - center.x) / length, (p.y - center.y) / length);
        site.depth = (site.depth - z_center) / length;
    }
    drawing
}

/// A paste or an empty-space placement has no bond back to the retained
/// drawing. Keep each such component intact, including the spacing between
/// multiple pasted molecules, while clearing the ink already on the sheet.
pub(super) fn separate_fragments(
    doc: &mut Document,
    before: &Document,
    ids: &[u64],
    existing: &HashSet<u64>,
    saved: Option<&mut Drawn>,
    frame: Option<(Point, Point)>,
) -> bool {
    let added: HashSet<_> = ids
        .iter()
        .copied()
        .filter(|id| !existing.contains(id))
        .collect();
    if added.is_empty() || added.len() == ids.len() {
        return false;
    }
    let mut movable = HashSet::new();
    let mut obstacles = Vec::new();
    let mut linked = Vec::new();
    for group in reshiki::molecule_names::components(doc, doc.atoms.iter().map(|a| a.id)) {
        if group.iter().all(|id| added.contains(id)) {
            movable.extend(group);
        } else {
            if group.iter().any(|id| existing.contains(id)) {
                linked.push(obstacles.len());
            }
            obstacles.push(group);
        }
    }
    if movable.is_empty() {
        return false;
    }
    // A newly bonded oxygen can read OH only after the edit is reconciled.
    // Measure the label that will actually be visible after the commit.
    reshiki::atom_labels::refresh::refresh_hydrogens(before, doc);
    obstacles.extend(doc.annotations.iter().map(|a| vec![a.id]));
    obstacles.extend(doc.arrows.iter().map(|a| vec![a.id]));
    let first_graphic = obstacles.len();
    obstacles.extend(doc.graphics.iter().map(|g| vec![g.id]));
    obstacles.push(movable.iter().copied().collect());
    let offset = |paper: &Document| {
        let mut bounds = reshiki::scene::selections_bounds(paper, &obstacles);
        let Some((left, right)) = bounds.pop().flatten() else {
            return (0., 0.);
        };
        let gap = paper.drawing_style.bond_length_world;
        // An outline around the linked molecule is usable space. Keep the
        // side strokes as obstacles, so a paste that cannot fit still clears
        // the far border. Check each layout against its own retained ink.
        let (ink, graphics) = bounds.split_at(first_graphic);
        let mut occupied: Vec<_> = ink.iter().flatten().copied().chain(frame).collect();
        for (graphic, extent) in paper.graphics.iter().zip(graphics) {
            let Some((mut lo, hi)) = *extent else {
                continue;
            };
            let simple_frame = graphic.kind.panel_capable()
                && graphic.axis_x.y == 0.
                && graphic.axis_y.x == 0.
                && graphic.text.is_none()
                && graphic
                    .panel
                    .as_ref()
                    .map_or(graphic.style.fill.is_none(), |panel| {
                        panel.dividers.is_empty() && panel.titles.is_empty()
                    });
            if simple_frame
                && !linked.is_empty()
                && linked.iter().all(|&i| {
                    ink.get(i).copied().flatten().is_some_and(|(a, b)| {
                        graphic.frame_contains(a) && graphic.frame_contains(b)
                    })
                })
            {
                let stroke = graphic.style.width();
                let corner = if graphic.kind == reshiki::graphics::GraphicKind::RoundedRectangle {
                    graphic.corner_radius()
                } else {
                    0.
                };
                let inset = stroke + gap.max(corner);
                if left.y >= lo.y + inset && right.y <= hi.y - inset {
                    occupied.push((lo, Point::new(lo.x + stroke, hi.y)));
                    lo.x = hi.x - stroke;
                }
            }
            occupied.push((lo, hi));
        }
        // The first empty space to the right may be the product side of a
        // reaction. Keep the fragment between the same arrows as its source.
        let source = linked
            .iter()
            .filter_map(|&i| ink.get(i).copied().flatten())
            .reduce(|(a, b), (c, d)| {
                (
                    Point::new(a.x.min(c.x), a.y.min(c.y)),
                    Point::new(b.x.max(d.x), b.y.max(d.y)),
                )
            });
        let (min_dx, max_dx) = source.map_or((f32::NEG_INFINITY, f32::INFINITY), |bounds| {
            reshiki::reactions::same_side_shifts(paper, bounds, (left, right))
        });
        let clear = |spans: &mut [(f32, f32)], (lo, hi): (f32, f32), mut shift: f32| {
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            for &(start, end) in spans.iter() {
                if hi + shift <= start - gap {
                    break;
                }
                shift = shift.max(end + gap - lo);
            }
            shift
        };
        let mut spans: Vec<_> = occupied
            .iter()
            .filter(|(lo, hi)| left.y < hi.y + gap && right.y > lo.y - gap)
            .map(|(lo, hi)| (lo.x, hi.x))
            .collect();
        let dx = clear(&mut spans, (left.x, right.x), 0_f32.max(min_dx));
        if dx < max_dx {
            return (dx, 0.);
        }
        // Search leftward by mirroring the intervals.
        for span in &mut spans {
            *span = (-span.1, -span.0);
        }
        let dx = -clear(&mut spans, (-right.x, -left.x), -max_dx);
        if dx > min_dx {
            return (dx, 0.);
        }
        // A tightly packed intermediate may have no horizontal slot.
        // Stack below it, clearing the ink in the column as well.
        let center = source.map_or(left.x, |(a, b)| a.lerp(b, 0.5).x);
        let dx = center - left.lerp(right, 0.5).x;
        spans.clear();
        spans.extend(
            occupied
                .iter()
                .filter(|(lo, hi)| left.x + dx < hi.x + gap && right.x + dx > lo.x - gap)
                .map(|(lo, hi)| (lo.y, hi.y)),
        );
        (dx, clear(&mut spans, (left.y, right.y), 0.))
    };
    let (dx, dy) = offset(doc);
    for atom in &mut doc.atoms {
        if movable.contains(&atom.id) {
            atom.position = atom.position.offset(dx, dy);
        }
    }
    if let Some(saved) = saved {
        // A flattened chain may be much shorter than its original drawing.
        // Exchange just the positions while measuring, keeping potentially
        // large model surfaces and pictures in place.
        let mut positions: HashMap<_, _> =
            saved.atoms.iter_mut().map(|(id, p, ..)| (*id, p)).collect();
        let mut exchange = |paper: &mut Document| {
            for atom in &mut paper.atoms {
                if let Some(p) = positions.get_mut(&atom.id) {
                    std::mem::swap(&mut atom.position, *p);
                }
            }
        };
        exchange(doc);
        let (dx, dy) = offset(doc);
        exchange(doc);
        for (id, p, ..) in &mut saved.atoms {
            if movable.contains(id) {
                *p = p.offset(dx, dy);
            }
        }
    }
    true
}

/// Plan against one 2D layout at a time. A saved drawing can face in the
/// opposite direction from the current projection. Unplaced atoms must not
/// influence the choice of a free direction, even on a subsequent Redo.
pub(super) fn attached_positions(
    doc: &Document,
    saved: Option<&Drawn>,
    structure: &Structure,
    bonds: &[Bond3],
    ids: &[Option<u64>],
    projection: Camera3d,
    scale: f32,
) -> HashMap<u64, Point> {
    let id = |i: usize| ids.get(i).copied().flatten();
    let mut fixed = HashSet::new();
    let mut added = HashSet::new();
    for (i, atom) in structure.atoms.iter().enumerate() {
        if atom.source.is_some() {
            fixed.insert(i);
        } else if let Some(id) = id(i) {
            added.insert(id);
        }
    }
    if added.is_empty() {
        return HashMap::new();
    }
    if structure
        .atoms
        .iter()
        .any(|a| a.copy_edit().is_some() && a.source.is_none())
        && let Some(positions) = copied_positions(doc, saved, structure, ids, &added)
    {
        return positions;
    }
    let mut paper = Document {
        atoms: doc
            .atoms
            .iter()
            .filter(|a| !added.contains(&a.id))
            .cloned()
            .collect(),
        bonds: doc
            .bonds
            .iter()
            .filter(|b| !added.contains(&b.a) && !added.contains(&b.b))
            .cloned()
            .collect(),
        drawing_style: doc.drawing_style.clone(),
        ..Document::default()
    };
    if let Some(saved) = saved {
        let original: HashMap<_, _> = saved.atoms.iter().map(|(id, p, ..)| (*id, *p)).collect();
        for atom in &mut paper.atoms {
            if let Some(&p) = original.get(&atom.id) {
                atom.position = p;
            }
        }
    }

    let length = paper.drawing_style.bond_length_world;
    let graph = structure.adjacency();
    let neighbors = |i: usize| graph.get(i).into_iter().flatten().copied();
    let mut result = HashMap::new();
    for bond in bonds {
        let [Some(a), Some(b)] = [bond.a, bond.b].map(|i| structure.atoms.get(i)) else {
            continue;
        };
        let (anchor, first, parent, child) = match (a.source, b.source) {
            (Some(_), None) => (bond.a, bond.b, a, b),
            (None, Some(_)) => (bond.b, bond.a, b, a),
            _ => continue,
        };
        if fixed.contains(&first) || id(first).is_none() {
            continue;
        }
        let Some(start) = id(anchor).and_then(|id| paper.atom(id)).map(|a| a.position) else {
            continue;
        };
        let scaffold = neighbors(anchor)
            .filter_map(|i| paper.atom(id(i)?))
            .map(|a| a.position)
            .collect::<Vec<_>>();
        let branches = neighbors(anchor)
            .filter(|&i| id(i).is_some() && !fixed.contains(&i))
            .collect::<Vec<_>>();
        let mut placed = Vec::new();
        // Lay out terminal arms together. Keep the regular spacing in an
        // open drawing, then try a tighter spread if a label would collide.
        if let [base] = scaffold.as_slice()
            && matches!(branches.len(), 2 | 3)
            && branches
                .iter()
                .all(|&i| neighbors(i).all(|j| j == anchor || id(j).is_none()))
        {
            let direction = (start.y - base.y).atan2(start.x - base.x);
            let step = 360. / (branches.len() + 1) as f32;
            let mut best = -1.;
            for (narrow, turn) in [
                (0., 0.),
                (0., 15.),
                (0., -15.),
                (15., 0.),
                (15., 15.),
                (15., -15.),
                (30., 0.),
                (30., 15.),
                (30., -15.),
            ] {
                let candidate = branches
                    .iter()
                    .enumerate()
                    .map(|(arm, &i)| {
                        let offset = arm as f32 - (branches.len() - 1) as f32 / 2.;
                        let a = direction + (offset * (step - narrow) + turn).to_radians();
                        (i, start.offset(length * a.cos(), length * a.sin()))
                    })
                    .collect::<Vec<_>>();
                let clearance = candidate
                    .iter()
                    .flat_map(|(_, p)| paper.atoms.iter().map(move |a| p.distance(a.position)))
                    .fold(length, f32::min);
                if clearance > best {
                    placed = candidate;
                    best = clearance;
                }
                if best >= 0.9 * length {
                    break;
                }
            }
        } else {
            let mut group = Vec::new();
            let mut pending = vec![first];
            fixed.insert(first);
            while let Some(i) = pending.pop() {
                group.push(i);
                pending.extend(neighbors(i).filter(|&j| fixed.insert(j)));
            }
            // Two arms of the same ring meet at the retained site. Face
            // the ring toward the page with its bisector pointing outward.
            let u = sub3(child.xyz, parent.xyz);
            let other = neighbors(anchor)
                .find(|&i| i != first && group.contains(&i))
                .and_then(|i| structure.atoms.get(i));
            if let ([base], Some(other)) = (scaffold.as_slice(), other) {
                let v = sub3(other.xyz, parent.xyz);
                let forward = add3(u, v);
                let side = cross3(cross3(u, v), forward);
                if len3(side) > 1e-5 {
                    let size = 2. * f64::from(length) / (len3(u) + len3(v));
                    let (sin, cos) = (start.y - base.y).atan2(start.x - base.x).sin_cos();
                    for &i in &group {
                        let Some(site) = structure.atoms.get(i) else {
                            continue;
                        };
                        let delta = sub3(site.xyz, parent.xyz);
                        let x = (size * dot3(delta, forward) / len3(forward)) as f32;
                        let y = (size * dot3(delta, side) / len3(side)) as f32;
                        placed.push((i, start.offset(cos * x - sin * y, sin * x + cos * y)));
                    }
                }
            }
            if placed.is_empty() {
                let to = reshiki::editing::bond_extension_at_length(
                    &paper,
                    start,
                    id(anchor),
                    bond.order,
                    length,
                );
                let [x, y, _] = projection.rotate_vec(u);
                let angle = (to.y - start.y).atan2(to.x - start.x) - (-y as f32).atan2(x as f32);
                let (sin, cos) = angle.sin_cos();
                for i in group {
                    let Some(site) = structure.atoms.get(i) else {
                        continue;
                    };
                    let [x, y, _] = projection.rotate_vec(sub3(site.xyz, child.xyz));
                    let (dx, dy) = (x as f32 * scale, -y as f32 * scale);
                    placed.push((i, to.offset(cos * dx - sin * dy, sin * dx + cos * dy)));
                }
            }
        }
        for (i, position) in placed {
            fixed.insert(i);
            let Some(mut atom) = id(i).and_then(|id| doc.atom(id)).cloned() else {
                continue;
            };
            result.insert(atom.id, position);
            atom.position = position;
            paper.atoms.push(atom);
        }
        if let (Some(a), Some(b)) = (id(anchor), id(first)) {
            paper.bonds.push(Bond::plain(a, b, bond.order, "plain"));
        }
    }
    result
}

// Use the same 2D solver as Clean Up. Only the new atoms move. The
// coordinates of the 3D model decide which side of an alkene a branch is on.
fn copied_positions(
    doc: &Document,
    saved: Option<&Drawn>,
    structure: &Structure,
    ids: &[Option<u64>],
    added: &HashSet<u64>,
) -> Option<HashMap<u64, Point>> {
    use reshiki::chemistry::{
        depict,
        document::{WORLD_PER_DEPICT_UNIT, prepare},
    };
    let sites: HashMap<_, _> = ids
        .iter()
        .zip(&structure.atoms)
        .filter_map(|(&id, atom)| Some((id?, atom)))
        .collect();
    let mut part = reshiki::editing::analysis_document(
        doc,
        &ids.iter().flatten().copied().collect::<Vec<_>>(),
    );
    part.models.clear();
    if let Some(saved) = saved {
        let original: HashMap<_, _> = saved.atoms.iter().map(|(id, p, ..)| (*id, *p)).collect();
        for atom in &mut part.atoms {
            if let Some(&p) = original.get(&atom.id) {
                atom.position = p;
            }
        }
    }
    let molecule = prepare(&part).ok()?;
    let mut state = molecule.state;
    let at = |i: usize| sites.get(molecule.ids.get(i)?).copied();
    let mut neighbors = vec![Vec::new(); molecule.ids.len()];
    for edge in &state.graph.bonds {
        neighbors.get_mut(edge.a)?.push(edge.b);
        neighbors.get_mut(edge.b)?.push(edge.a);
    }
    // On reuse of a methyl ID the alkene can start on a fixed site.
    // Use its fixed neighbor as the reference, even when another arm
    // has higher CIP priority. That bond is already drawn.
    let control = |a: usize, b: usize| {
        neighbors
            .get(a)?
            .iter()
            .copied()
            .filter(|&i| i != b)
            .min_by_key(|&i| at(i).is_none_or(|a| a.source.is_none()))
    };
    for (edge, meta) in state.graph.bonds.iter().zip(&mut state.metadata.bonds) {
        if edge.order != 2
            || (at(edge.a)?.copy_edit().is_none() && at(edge.b)?.copy_edit().is_none())
        {
            continue;
        }
        if state
            .rings
            .atoms
            .iter()
            .any(|ring| ring.contains(&edge.a) && ring.contains(&edge.b))
        {
            continue;
        }
        let Some((left, right)) = control(edge.a, edge.b).zip(control(edge.b, edge.a)) else {
            continue;
        };
        meta.stereo_atoms = vec![left, right];
        let cosine = reshiki::qcdata::double_bond_cosine([
            at(left)?.xyz,
            at(edge.a)?.xyz,
            at(edge.b)?.xyz,
            at(right)?.xyz,
        ])?;
        meta.stereo = if cosine > 0. { 4 } else { 5 };
    }
    let ranks = state
        .properties
        .atoms
        .iter()
        .map(|a| a.cip_rank)
        .collect::<Vec<_>>();
    let fixed = molecule
        .ids
        .iter()
        .zip(&molecule.positions)
        .enumerate()
        .filter(|(_, (id, _))| !added.contains(id))
        .map(|(i, (_, p))| (i, depict::geometry::Point { x: p.x, y: p.y }))
        .collect::<depict::geometry::Coordinates>();
    let result = depict::compute(
        &state,
        &ranks,
        Some(&fixed),
        depict::Options {
            canonical_orientation: false,
            bond_length: f64::from(doc.drawing_style.bond_length_world) / WORLD_PER_DEPICT_UNIT,
            ..Default::default()
        },
    )
    .ok()?;
    // A first send from an independent Studio tab has no fixed atom.
    // Keep the center chosen on the destination page.
    let (dx, dy) = if fixed.is_empty() {
        let (x, y) = molecule
            .positions
            .iter()
            .zip(&result.positions)
            .fold((0., 0.), |(x, y), (a, b)| (x + a.x - b.x, y + a.y - b.y));
        let count = molecule.ids.len() as f64;
        (x / count, y / count)
    } else {
        (0., 0.)
    };
    Some(
        molecule
            .ids
            .into_iter()
            .zip(result.positions)
            .filter(|(id, _)| added.contains(id))
            .map(|(id, p)| {
                (
                    id,
                    Point::new(
                        ((p.x + dx) * WORLD_PER_DEPICT_UNIT) as f32,
                        (-(p.y + dy) * WORLD_PER_DEPICT_UNIT) as f32,
                    ),
                )
            })
            .collect(),
    )
}
