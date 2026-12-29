//! A terminal branch may still be folded over the metal or a neighbour.
//! Turn only branches separated by a single, acyclic bond. Both a chelate
//! path and any other path back to a metal rule out the cut.
use super::{Positions, faults, heading};
use crate::document::{Document, Point};
use std::collections::{HashMap, HashSet};

struct Arm {
    pivot: u64,
    root: u64,
    atoms: Vec<u64>,
    max_turn: f32,
    metal_contact: bool,
}

fn arms(doc: &Document) -> Vec<Arm> {
    let mut links = HashMap::<u64, Vec<u64>>::new();
    let mut distance = HashMap::new();
    let mut queue = std::collections::VecDeque::new();
    for atom in doc
        .atoms
        .iter()
        .filter(|a| crate::joining::coordination_metal(a))
    {
        distance.insert(atom.id, 0);
        queue.push_back(atom.id);
    }
    for b in &doc.bonds {
        links.entry(b.a).or_default().push(b.b);
        links.entry(b.b).or_default().push(b.a);
    }
    while let Some(id) = queue.pop_front() {
        let d = distance.get(&id).copied().unwrap_or_default();
        for &next in links.get(&id).into_iter().flatten() {
            if let std::collections::hash_map::Entry::Vacant(entry) = distance.entry(next) {
                entry.insert(d + 1);
                queue.push_back(next);
            }
        }
    }
    let mut arms: Vec<_> = doc
        .bonds
        .iter()
        .filter_map(|b| {
            let (pivot, root) = if distance.get(&b.a)? < distance.get(&b.b)? {
                (b.a, b.b)
            } else {
                (b.b, b.a)
            };
            let depth = *distance.get(&pivot)?;
            if depth == 0 {
                if !b.is_dative() || doc.atom(pivot)?.stereo.is_some() {
                    return None;
                }
            } else if b.order != 1 {
                return None;
            }
            let mut seen = HashSet::new();
            let mut atoms = Vec::new();
            let mut pending = vec![root];
            while let Some(id) = pending.pop() {
                if !seen.insert(id) {
                    continue;
                }
                if *distance.get(&id)? <= depth {
                    return None;
                }
                atoms.push(id);
                for &next in links.get(&id)? {
                    if !(id == root && next == pivot) {
                        pending.push(next);
                    }
                }
            }
            // Keep sp axes straight and allow only small adjustments to
            // trigonal angles. A reflection across the bond preserves both.
            let max_turn = doc
                .bonds
                .iter()
                .filter(|b| b.a == pivot || b.b == pivot)
                .map(|b| match b.order {
                    3 => 0,
                    2 | 4 => 30,
                    _ => 75,
                })
                .min()? as f32;
            Some(Arm {
                pivot,
                root,
                atoms,
                max_turn,
                metal_contact: depth == 0,
            })
        })
        .collect();
    arms.sort_by_key(|a| std::cmp::Reverse(a.atoms.len()));
    arms
}

// Extra clearance for atom labels in units of a normal bond.
pub(super) fn label_radius(element: &str) -> f32 {
    match element {
        "C" => 0.,
        "Cl" | "Br" => 0.31,
        _ => 0.16,
    }
}

/// Penalize near misses as well as outright collisions. Moving the whole
/// branch leaves all of its internal bond lengths and ring angles intact.
pub(super) fn cost(doc: &Document, points: &Positions) -> usize {
    let bond = doc.drawing_style.bond_length_world;
    let mut score = 100 * faults(doc, points);
    let atoms: Vec<_> = doc
        .atoms
        .iter()
        .filter_map(|a| {
            let label = label_radius(&a.element);
            Some((a.id, *points.get(&a.id)?, label))
        })
        .collect();
    for (i, (id, a, ra)) in atoms.iter().enumerate() {
        for (other, b, rb) in atoms.iter().skip(i + 1) {
            let clear = 0.65 + ra + rb;
            let shortfall = clear - a.distance(*b) / bond;
            if shortfall > 0. && doc.bond_between(*id, *other).is_none() {
                score += 1 + (shortfall * 100.) as usize;
            }
        }
    }
    score
}

pub(super) fn relieve(doc: &mut Document) {
    if doc.atoms.len() < 8 {
        return;
    }
    let mut points: Positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    // The positions map contains real atoms only. A virtual anchor and
    // its line must not count as several crossing donor-to-metal spokes.
    let view = crate::scene::label_view(doc);
    // After resolving collisions, separate any single bond that looks
    // like a second stroke on a donor-to-metal line. Never trade a clear
    // layout for a wider angle. Also keep a bend at a skeletal carbon
    // between the metal and the first single bond of an alkyl group.
    let bond = view.drawing_style.bond_length_world;
    let mut bends = Vec::new();
    for contact in &view.bonds {
        let (donor, metal) = if contact.is_dative() {
            (contact.a, contact.b)
        } else if contact.order == 1
            && view
                .atom(contact.a)
                .is_some_and(crate::joining::coordination_metal)
        {
            (contact.b, contact.a)
        } else if contact.order == 1
            && view
                .atom(contact.b)
                .is_some_and(crate::joining::coordination_metal)
        {
            (contact.a, contact.b)
        } else {
            continue;
        };
        let hidden = view
            .atom(donor)
            .is_some_and(|a| a.element == "C" && !crate::atom_labels::visible(a, &view))
            && view
                .bonds
                .iter()
                .filter(|b| b.a == donor || b.b == donor)
                .count()
                == 2;
        if !hidden && !contact.is_dative() {
            continue;
        }
        for edge in view.bonds.iter().filter(|e| e.order == 1) {
            let end = if edge.a == donor {
                edge.b
            } else if edge.b == donor {
                edge.a
            } else {
                continue;
            };
            if end != metal {
                bends.push((donor, metal, end, hidden, contact.is_dative()));
            }
        }
    }
    let rank = |points: &Positions| {
        let clashes = cost(&view, points);
        let mut close = Vec::new();
        // Use a visible bend to break ties even if a different ligand
        // has a near miss. A smaller collision score still wins first.
        for &(donor, metal, end, hidden, dative) in &bends {
            let (Some(&a), Some(&b), Some(&p)) =
                (points.get(&donor), points.get(&metal), points.get(&end))
            else {
                continue;
            };
            if hidden && crate::graphics::segment_distance(a, p, b) < 0.25 * bond
                || dative && clashes == 0 && crate::graphics::segment_distance(p, a, b) < 0.7 * bond
            {
                close.push((donor, end));
            }
        }
        (clashes, close)
    };
    let (clashes, mut crowded) = rank(&points);
    let mut score = (clashes, crowded.len());
    if score == (0, 0) {
        return;
    }
    let mut arms = arms(doc);
    // Bounded local search. Prefer the smallest turn, then a flip about
    // the same bond. A second pass can free an arm blocked by a later one.
    for pass in 0..2 {
        let before = score;
        if score.0 == 0 {
            // Only a turn at a crowded donor can change its contact angle.
            // Revisit the list after clearance improves so unrelated arms
            // do not use up the second pass.
            arms.retain(|a| crowded.contains(&(a.pivot, a.root)));
        }
        for arm in arms.iter().take(24) {
            let (Some(&pivot), Some(&root)) = (points.get(&arm.pivot), points.get(&arm.root))
            else {
                continue;
            };
            let axis = heading(pivot, root).to_degrees();
            // Share a turn between the two ends of an aryl–aryl bridge.
            // This keeps both substituents close to the ring bisectors.
            let biaryl = !arm.metal_contact
                && arm.max_turn == 30.
                && doc
                    .bonds
                    .iter()
                    .any(|b| matches!(b.order, 2 | 4) && (b.a == arm.root || b.b == arm.root));
            let mut replacement = None;
            // On a collapsed provisional drawing a pendant can point
            // into its own ring. Recover the outer bisector in one move.
            let outward = if !arm.metal_contact && arm.max_turn > 0. && score.0 >= 100 {
                let mut others = doc.bonds.iter().filter_map(|b| {
                    let n = if b.a == arm.pivot {
                        b.b
                    } else if b.b == arm.pivot {
                        b.a
                    } else {
                        return None;
                    };
                    if n == arm.root || b.is_dative() {
                        return None;
                    }
                    points.get(&n)
                });
                match (others.next(), others.next(), others.next()) {
                    (Some(a), Some(b), None)
                        if a.lerp(*b, 0.5).distance(pivot)
                            > 0.1 * doc.drawing_style.bond_length_world =>
                    {
                        let turn = heading(a.lerp(*b, 0.5), pivot).to_degrees() - axis;
                        Some((false, (turn + 180.).rem_euclid(360.) - 180.))
                    }
                    _ => None,
                }
            } else {
                None
            };
            for (flip, angle) in [
                (true, 0.),
                (false, 15.),
                (false, -15.),
                (false, 30.),
                (false, -30.),
                (true, 15.),
                (true, -15.),
                (false, 45.),
                (false, -45.),
                (true, 30.),
                (true, -30.),
                (false, 60.),
                (false, -60.),
                (false, 75.),
                (false, -75.),
            ]
            .into_iter()
            .chain(outward)
            {
                // Tilt a whole monodentate ligand by at most one step to
                // clear a neighbouring ring. Never reflect it at the metal.
                if (arm.metal_contact && (pass > 0 || flip || f32::abs(angle) > 15.))
                    || (arm.atoms.len() == 1 && flip)
                    || (outward != Some((flip, angle))
                        && (f32::abs(angle) > arm.max_turn
                            || (f32::abs(angle) > 30. && (score.0 < 100 || arm.atoms.len() == 1))))
                {
                    continue;
                }
                let share = if biaryl && outward != Some((flip, angle)) {
                    angle / 2.
                } else {
                    0.
                };
                let angle = angle - share;
                let mut trial = points.clone();
                for id in &arm.atoms {
                    if let Some(p) = trial.get_mut(id) {
                        if share != 0. {
                            *p = p.turned(root, if flip { -share } else { share });
                        }
                        if flip {
                            let local = p.turned(pivot, -axis);
                            *p = Point::new(local.x, 2. * pivot.y - local.y)
                                .turned(pivot, axis + angle);
                        } else {
                            *p = p.turned(pivot, angle);
                        }
                    }
                }
                let (clashes, close) = rank(&trial);
                let candidate = (clashes, close.len());
                if candidate < score {
                    score = candidate;
                    crowded = close;
                    replacement = Some(trial);
                    if score == (0, 0) {
                        break;
                    }
                }
            }
            if let Some(best) = replacement {
                points = best;
            }
            if score == (0, 0) {
                break;
            }
        }
        if score == (0, 0) || score == before {
            break;
        }
    }
    drop(view);
    for a in &mut doc.atoms {
        if let Some(&p) = points.get(&a.id) {
            a.position = p;
        }
    }
}

#[test]
fn a_close_pair_elsewhere_does_not_flatten_a_covalent_ethyl_group() {
    let mut doc = Document::default();
    let l = doc.drawing_style.bond_length_world;
    let [pt, ch2, me, cl, br, a, b, c] = [
        ("Pt", 0., 0.),
        ("C", 2., 0.),
        ("C", 3., 0.),
        ("Cl", 0., -2.),
        ("Br", 1.2, -2.),
        ("C", 0., 2.),
        ("C", -0.87, 2.5),
        ("C", -1.74, 2.),
    ]
    .map(|(symbol, x, y)| doc.add_atom(symbol, Point::new(l * x, l * y)));
    let edges = [
        (pt, ch2),
        (ch2, me),
        (pt, cl),
        (br, pt),
        (a, pt),
        (b, a),
        (b, c),
    ];
    for (u, v) in edges {
        doc.add_bond(u, v, 1, "plain");
    }
    let points = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    assert!((1..100).contains(&cost(&doc, &points)));
    relieve(&mut doc);
    let at = |id| doc.atom(id).unwrap().position;
    assert!(crate::graphics::segment_distance(at(ch2), at(pt), at(me)) >= 0.25 * l);
    for (u, v) in edges {
        let old = points[&u].distance(points[&v]);
        assert!((at(u).distance(at(v)) - old).abs() < 0.01);
    }
}
