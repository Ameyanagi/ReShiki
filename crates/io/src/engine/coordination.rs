//! Conventional flat drawings of mononuclear coordination complexes.
//!
//! Donors take evenly spaced sites around the metal in their existing cyclic
//! order, and a chelate spans two adjacent sites. Only positions change.
//! The caller leaves out components with stereochemistry or projected bonds.
use crate::{
    chemistry::{depict, document as molecular, ranking},
    document::{Atom, Document, Point},
};
use std::{
    collections::{HashMap, HashSet},
    f32::consts::{PI, TAU},
};

mod cp;

type Positions = HashMap<u64, Point>;

/// One ligand, with the one or two donors bound to the metal.
struct Ligand {
    atoms: HashSet<u64>,
    donors: Vec<u64>,
}

/// Lay out one connected component. `false` leaves the document untouched.
pub(super) fn layout(doc: &mut Document, original: Option<&Positions>) -> bool {
    if cp::layout(doc) {
        return true;
    }
    let Some(positions) = arrange(doc, original) else {
        return false;
    };
    for atom in &mut doc.atoms {
        if let Some(&position) = positions.get(&atom.id) {
            atom.position = position;
        }
    }
    true
}

fn arrange(doc: &Document, original: Option<&Positions>) -> Option<Positions> {
    let mut metals = doc
        .atoms
        .iter()
        .filter(|atom| crate::joining::coordination_metal(atom));
    let metal = metals.next()?;
    if metals.next().is_some() {
        return None;
    }
    let contacts: Vec<_> = doc
        .bonds
        .iter()
        .filter(|bond| bond.a == metal.id || bond.b == metal.id)
        .collect();
    let sites = contacts.len();
    if !matches!(sites, 4 | 6)
        || !contacts.iter().any(|bond| bond.is_dative())
        || contacts.iter().any(|bond| bond.order == 0)
    {
        return None;
    }

    let mut ligands = ligands(doc, metal.id)?;
    let chelated = ligands.iter().any(|ligand| ligand.donors.len() == 2);
    let step = TAU / sites as f32;
    // Chelates start at the top of a hexagon or on the left of a square.
    let first = match (sites, chelated) {
        (6, _) => 4. * PI / 3.,
        (_, true) => 3. * PI / 4.,
        _ => 0.,
    };
    let current: Positions = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    // The provisional solver can mirror or permute a whole ligand on cleanup.
    // Read the cyclic order from the drawing, and shapes from the new layout.
    let reference = original.unwrap_or(&current);
    let center = *reference.get(&metal.id)?;
    for ligand in &mut ligands {
        if let [a, b] = ligand.donors.as_mut_slice() {
            let (lo, hi) = ((*a).min(*b), (*a).max(*b));
            (*a, *b) = if in_order(center, *reference.get(&lo)?, *reference.get(&hi)?) {
                (lo, hi)
            } else {
                (hi, lo)
            };
        }
    }
    let direction = |ligand: &Ligand| {
        let (x, y) = ligand
            .donors
            .iter()
            .filter_map(|id| reference.get(id))
            .fold((0., 0.), |(x, y), p| {
                (x + p.x - center.x, y + p.y - center.y)
            });
        (y.atan2(x) - first + step / 2.).rem_euclid(TAU)
    };
    ligands.sort_by(|a, b| direction(a).total_cmp(&direction(b)));
    if let Some(start) = ligands.iter().position(|ligand| ligand.donors.len() == 2) {
        ligands.rotate_left(start);
    }

    let bond = doc.drawing_style.bond_length_world;
    // Leave a visible arrow between the metal and donor labels:
    // 80 world units for 42-unit bonds and 10 pt labels.
    let radius = 1.2 * bond + doc.drawing_style.font_size();
    // Bulky ligands may need longer arrows. Keep the shortest that fits.
    let mut best = None;
    let mut fewest = faults(doc, &current).saturating_add(1);
    for scale in [1., 1.25, 1.5] {
        let placed = place(doc, metal, &ligands, &current, first, step, scale * radius)?;
        let count = faults(doc, &placed);
        if count < fewest {
            fewest = count;
            best = Some(placed);
        }
        if count == 0 {
            break;
        }
    }
    best
}

/// Put every ligand on its site or sites, going around the metal.
fn place(
    doc: &Document,
    metal: &Atom,
    ligands: &[Ligand],
    current: &Positions,
    first: f32,
    step: f32,
    radius: f32,
) -> Option<Positions> {
    let bond = doc.drawing_style.bond_length_world;
    let mut placed = Positions::from([(metal.id, metal.position)]);
    let mut site = 0;
    for ligand in ligands {
        let angle = first + step * (site as f32 + (ligand.donors.len() - 1) as f32 / 2.);
        site += ligand.donors.len();
        placed.extend(match *ligand.donors.as_slice() {
            [donor] => {
                let from = *current.get(&donor)?;
                if from.distance(metal.position) < 0.1 * bond {
                    return None;
                }
                let turn = angle - heading(metal.position, from);
                let to = polar(metal.position, radius, angle);
                moved(current, &ligand.atoms, from, turn, to)?
            }
            [a, b] => chelate(doc, metal, ligand, [a, b], angle, step / 2., radius)?,
            _ => return None,
        });
    }
    Some(placed)
}

/// The pieces left when the metal is removed. Ligands with more than two
/// donors need their own shapes and are not handled here.
fn ligands(doc: &Document, metal: u64) -> Option<Vec<Ligand>> {
    let mut neighbors = HashMap::<u64, Vec<u64>>::new();
    for bond in &doc.bonds {
        neighbors.entry(bond.a).or_default().push(bond.b);
        neighbors.entry(bond.b).or_default().push(bond.a);
    }
    let donors = neighbors.get(&metal)?;
    let mut seen = HashSet::from([metal]);
    let mut found = Vec::new();
    for &donor in donors {
        if seen.contains(&donor) {
            continue;
        }
        let mut atoms = HashSet::new();
        let mut pending = vec![donor];
        while let Some(id) = pending.pop() {
            if seen.insert(id) {
                atoms.insert(id);
                pending.extend(neighbors.get(&id).into_iter().flatten());
            }
        }
        let donors: Vec<_> = donors
            .iter()
            .copied()
            .filter(|id| atoms.contains(id))
            .collect();
        if donors.len() > 2 {
            return None;
        }
        found.push(Ligand { atoms, donors });
    }
    (seen.len() == doc.atoms.len()).then_some(found)
}

/// Place a chelate symmetrically about `angle`, with its bridge outside and
/// its first donor at the smaller angle.
fn chelate(
    doc: &Document,
    metal: &Atom,
    ligand: &Ligand,
    donors: [u64; 2],
    angle: f32,
    half: f32,
    radius: f32,
) -> Option<Positions> {
    let bond = doc.drawing_style.bond_length_world;
    // Shorten the arrows, within reason, before narrowing the bite.
    let reach = |bite: f32| (bite / (2. * half.sin())).clamp(0.75 * radius, radius);
    if let Some(chain) = chain(doc, ligand, donors) {
        let bonds = chain.len() - 1;
        let widest = match bonds {
            1 => bond,
            2 => 3_f32.sqrt() * bond,
            _ => 2. * bond,
        };
        let reach = reach(widest);
        let bite = widest.min(2. * reach * half.sin());
        let height = (reach * reach - bite * bite / 4.).sqrt();
        return Some(
            chain
                .into_iter()
                .zip(arc(bonds, bond, bite))
                .map(|(id, (out, across))| {
                    let (sin, cos) = angle.sin_cos();
                    let out = height + out;
                    let point = metal
                        .position
                        .offset(out * cos - across * sin, out * sin + across * cos);
                    (id, point)
                })
                .collect(),
        );
    }

    // Draw any other ligand on its own with the metal, because a crowded spiro
    // layout can collapse it.
    let mut donors = donors;
    let mut shape = redraw(doc, metal.id, ligand, &mut donors)?;
    let [a, b] = donors;
    if !in_order(*shape.get(&metal.id)?, *shape.get(&a)?, *shape.get(&b)?) {
        // Turning over a flat ligand without stereochemistry is safe.
        for point in shape.values_mut() {
            point.x = -point.x;
        }
    }
    let (a, b) = (*shape.get(&a)?, *shape.get(&b)?);
    let center = *shape.get(&metal.id)?;
    let middle = a.lerp(b, 0.5);
    let bite = a.distance(b);
    let reach = reach(bite);
    if bite < 0.5 * bond || bite > 1.9 * reach {
        return None;
    }
    // Outward is the side of the donor pair facing away from the metal.
    let outward = heading(a, b) + PI / 2.;
    let side = (middle.x - center.x) * outward.cos() + (middle.y - center.y) * outward.sin();
    if side.abs() < 0.1 * bond {
        return None;
    }
    let outward = if side < 0. { outward + PI } else { outward };
    let height = (reach * reach - bite * bite / 4.).sqrt();
    let to = polar(metal.position, height, angle);
    moved(&shape, &ligand.atoms, middle, angle - outward, to)
}

/// Donor-to-donor atom order for a short ligand that is only a bridge.
fn chain(doc: &Document, ligand: &Ligand, [start, end]: [u64; 2]) -> Option<Vec<u64>> {
    if ligand.atoms.len() > 6 {
        return None;
    }
    let mut chain = vec![start];
    let mut last = start;
    while last != end {
        let mut next = doc.bonds.iter().filter_map(|bond| {
            let other = match last {
                id if id == bond.a => bond.b,
                id if id == bond.b => bond.a,
                _ => return None,
            };
            (ligand.atoms.contains(&other) && !chain.contains(&other)).then_some(other)
        });
        let atom = next.next()?;
        if next.next().is_some() {
            return None;
        }
        chain.push(atom);
        last = atom;
    }
    (chain.len() == ligand.atoms.len()).then_some(chain)
}

/// Points joined by equal bonds on a circular arc over a chord, as distances
/// outward from the chord and along it.
fn arc(bonds: usize, length: f32, chord: f32) -> Vec<(f32, f32)> {
    if bonds == 1 {
        return vec![(0., -chord / 2.), (0., chord / 2.)];
    }
    let count = bonds as f32;
    // The chord shrinks steadily as each bond turns further.
    let (mut low, mut high) = (0., TAU / count);
    for _ in 0..24 {
        let turn: f32 = (low + high) / 2.;
        if length * (count * turn / 2.).sin() > chord * (turn / 2.).sin() {
            low = turn;
        } else {
            high = turn;
        }
    }
    let radius = length / (2. * (high / 2.).sin());
    let edge = count * high / 2.;
    (0..=bonds)
        .map(|i| {
            let (sin, cos) = (i as f32 * high - edge).sin_cos();
            (radius * (cos - edge.cos()), radius * sin)
        })
        .collect()
}

fn redraw(doc: &Document, metal: u64, ligand: &Ligand, donors: &mut [u64; 2]) -> Option<Positions> {
    let keep = |id: u64| id == metal || ligand.atoms.contains(&id);
    let part = Document {
        atoms: doc.atoms.iter().filter(|a| keep(a.id)).cloned().collect(),
        bonds: doc
            .bonds
            .iter()
            .filter(|b| keep(b.a) && keep(b.b))
            .cloned()
            .collect(),
        ..Document::default()
    };
    let molecule = molecular::prepare(&part).ok()?;
    let options = depict::Options {
        bond_length: doc.drawing_style.bond_length_world.into(),
        use_ring_templates: true,
        ..depict::Options::default()
    };
    let ranks = vec![None; molecule.ids.len()];
    let drawn = depict::compute(&molecule.state, &ranks, None, options).ok()?;
    // In a symmetric chelate such as acac, the choice of which oxygen
    // carries the minus sign is a resonance convention. Put the carbonyl
    // first in each copy. Keep the drawn order for inequivalent ends.
    let [a, b] = *donors;
    let (left, right) = (doc.atom(a)?, doc.atom(b)?);
    if left.element == "O" && right.element == "O" && (left.charge, right.charge) == (-1, 0) {
        let i = molecule.ids.iter().position(|&id| id == a)?;
        let j = molecule.ids.iter().position(|&id| id == b)?;
        let mut state = molecule.state;
        state.graph.atoms.get_mut(i)?.charge = 0;
        for (bond, conjugated) in state.graph.bonds.iter_mut().zip(state.conjugated) {
            if conjugated && bond.order == 2 {
                bond.order = 1;
            }
        }
        let options = ranking::Options {
            break_ties: false,
            ..Default::default()
        };
        // Use the original H counts when comparing the two ligand arms.
        if let Ok(classes) = ranking::rank_cached(
            &state.graph,
            &state.rings.atoms,
            &state.metadata,
            options,
            &state.valences,
        ) && classes.get(i) == classes.get(j)
        {
            donors.swap(0, 1);
        }
    }
    Some(
        molecule
            .ids
            .into_iter()
            .zip(drawn.positions)
            .map(|(id, p)| (id, Point::new(p.x as f32, -p.y as f32)))
            .collect(),
    )
}

/// Turn atoms about `from`, then carry that point to `to`.
fn moved(
    shape: &Positions,
    atoms: &HashSet<u64>,
    from: Point,
    turn: f32,
    to: Point,
) -> Option<Positions> {
    atoms
        .iter()
        .map(|id| {
            let point = shape.get(id)?.turned(from, turn.to_degrees());
            Some((*id, point.offset(to.x - from.x, to.y - from.y)))
        })
        .collect()
}

/// Whether the angle about `center` grows from `a` to `b`.
fn in_order(center: Point, a: Point, b: Point) -> bool {
    (a.x - center.x) * (b.y - center.y) >= (a.y - center.y) * (b.x - center.x)
}

fn heading(from: Point, to: Point) -> f32 {
    (to.y - from.y).atan2(to.x - from.x)
}

fn polar(center: Point, radius: f32, angle: f32) -> Point {
    center.offset(radius * angle.cos(), radius * angle.sin())
}

/// Overlapping atoms, crossing bonds and atoms lying on unrelated bonds.
/// A new layout must not add any.
fn faults(doc: &Document, positions: &Positions) -> usize {
    let near = 0.5 * doc.drawing_style.bond_length_world;
    let points: Vec<_> = doc
        .atoms
        .iter()
        .filter_map(|atom| Some((atom.id, *positions.get(&atom.id)?)))
        .collect();
    let overlaps = points
        .iter()
        .enumerate()
        .flat_map(|(i, (_, p))| points.iter().skip(i + 1).map(move |(_, q)| p.distance(*q)))
        .filter(|distance| *distance < near)
        .count();
    let lines: Vec<_> = doc
        .bonds
        .iter()
        .filter_map(|b| Some((b.a, b.b, *positions.get(&b.a)?, *positions.get(&b.b)?)))
        .collect();
    // Which side of a line a point is on; zero within rounding error of it,
    // so that collinear bonds across the metal do not count as crossing.
    let side = |a: Point, b: Point, p: Point| {
        let area = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        if area.abs() < 1e-3 * near * near {
            0.
        } else {
            area.signum()
        }
    };
    let crossings = lines
        .iter()
        .enumerate()
        .flat_map(|(i, first)| lines.iter().skip(i + 1).map(move |second| (first, second)))
        .filter(|((a, b, p, q), (c, d, r, s))| {
            a != c
                && a != d
                && b != c
                && b != d
                && side(*p, *q, *r) * side(*p, *q, *s) < 0.
                && side(*r, *s, *p) * side(*r, *s, *q) < 0.
        })
        .count();
    let covered = lines
        .iter()
        .flat_map(|line| points.iter().map(move |point| (line, point)))
        .filter(|((a, b, p, q), (id, point))| {
            id != a && id != b && crate::graphics::segment_distance(*point, *p, *q) < near / 2.
        })
        .count();
    overlaps + crossings + covered
}
