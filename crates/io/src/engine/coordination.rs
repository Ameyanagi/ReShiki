//! Draw metal complexes from their coordination sites and ligand connectivity.
//!
//! Donors keep their cyclic order around the metal. Bulky ligands can take
//! wider sectors, and chelates span adjacent sites. Only positions change.
//! Explicit metal stereochemistry keeps the axes set by the stereo solver.
use crate::{
    chemistry::{depict, document as molecular, ranking},
    document::{Atom, Document, Point},
};
use std::{
    collections::{HashMap, HashSet},
    f32::consts::{PI, TAU},
};

mod branches;
mod carbon;
mod chelates;
mod cp;
mod pi;
mod pincer;
mod quality;
mod relax;
mod rigid;
mod tripod;
mod turns;

pub(crate) use carbon::carbon_donor_charge_pairs;
pub(super) use carbon::label_carbon_donors;
pub(crate) use rigid::expanded_ring_bond;

type Positions = HashMap<u64, Point>;

/// One ligand, with its donors bound to the metal.
struct Ligand {
    atoms: HashSet<u64>,
    donors: Vec<u64>,
}

/// Give the metal and donor labels room without changing a single ray of a
/// square-planar, trigonal-bipyramidal or octahedral stereo seed.
pub(super) fn extend_rays(doc: &mut Document) -> bool {
    let mut metals = doc
        .atoms
        .iter()
        .filter(|a| crate::joining::coordination_metal(a));
    let Some(metal) = metals.next() else {
        return false;
    };
    if metals.next().is_some() {
        return false;
    }
    let Some(ligands) = ligands(doc, metal.id) else {
        return false;
    };
    let current = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
    let radius = 1.2 * doc.drawing_style.bond_length_world + doc.drawing_style.font_size();
    let (Some(mut points), cost) = fit_ligands(doc, |scale| {
        extend_mono(metal, &ligands, &current, radius, scale, None)
    }) else {
        return false;
    };
    // A stereo seed fixes the metal rays. Lengthening a ray cannot
    // separate two rings on the same donor. Try fanning those arms in place.
    if cost > 0 && ligands.iter().any(|ligand| ligand.atoms.len() >= 12) {
        let (alternative, clashes) = fit_ligands(doc, |scale| {
            extend_mono(metal, &ligands, &current, radius, scale, Some(doc))
        });
        if clashes < cost
            && let Some(clearer) = alternative
        {
            points = clearer;
        }
    }
    for atom in &mut doc.atoms {
        if let Some(&p) = points.get(&atom.id) {
            atom.position = p;
        }
    }
    carbon::align(doc);
    true
}

/// Lay out one connected component. `false` leaves the document untouched.
pub(super) fn layout(doc: &mut Document, original: Option<&Positions>) -> bool {
    // Try the preferred projection first. More expensive placements run
    // only if the actual labels or strokes reveal a problem.
    let view = crate::scene::label_view(doc);
    // A macrocycle surrounds its metal. A radial placement can put the
    // metal outside the ring even if none of the drawn lines cross.
    let mut best = None;
    if matches!(view, std::borrow::Cow::Borrowed(_))
        && let Some((score, ring)) = chelates::macrocycle(doc, original)
    {
        if score.readable() {
            *doc = ring;
            return true;
        }
        best = Some((score, ring));
    }
    let face = cp::arrange(doc).or_else(|| pi::arrange(doc));
    // A grouped face is already projected. A planar rigid redraw could
    // erase that perspective to save a few units of label clearance.
    let projected = face.is_some() && matches!(view, std::borrow::Cow::Owned(_));
    let primary = face.or_else(|| arrange(doc, original, &view));
    let rigid = std::iter::once_with(|| {
        if projected {
            None
        } else {
            rigid::place(doc, original, false)
        }
    });
    let relaxed = std::iter::once_with(|| match &view {
        // Relaxation needs a one-to-one mapping of atoms to displayed sites.
        std::borrow::Cow::Borrowed(_) => relax::place(doc, &view, None),
        std::borrow::Cow::Owned(_) => None,
    });
    let spread = std::iter::once_with(|| {
        if projected || quality::measure(doc).clear() {
            None
        } else {
            rigid::place(doc, original, true)
        }
    });
    for points in std::iter::once(primary)
        .chain(rigid)
        .chain(relaxed)
        .chain(spread)
        .flatten()
    {
        let mut trial = doc.clone();
        if !install(&mut trial, &points) {
            continue;
        }
        carbon::align(&mut trial);
        turns::relieve(&mut trial);
        let score = quality::finish(&mut trial, None);
        if best.as_ref().is_none_or(|(q, _)| score < *q) {
            best = Some((score, trial));
            if score.readable() {
                break;
            }
        }
    }
    let Some((score, trial)) = best else {
        return false;
    };
    if !score.readable() {
        let baseline = quality::measure(doc);
        if baseline.clear() {
            return false;
        }
        if let Some(clear) = chelates::slide(&trial) {
            *doc = clear;
            return true;
        }
        if score > baseline {
            return false;
        }
    }
    *doc = trial;
    true
}

fn install(doc: &mut Document, points: &Positions) -> bool {
    if points.len() != doc.atoms.len()
        || !doc
            .atoms
            .iter()
            .all(|a| points.get(&a.id).is_some_and(|p| p.is_finite()))
    {
        return false;
    }
    for a in &mut doc.atoms {
        if let Some(&p) = points.get(&a.id) {
            a.position = p;
        }
    }
    true
}

fn arrange(doc: &Document, original: Option<&Positions>, view: &Document) -> Option<Positions> {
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
    if !(2..=8).contains(&sites) || contacts.iter().any(|bond| bond.order == 0) {
        return None;
    }

    let mut ligands = ligands(doc, metal.id)?;
    if let [ligand] = ligands.as_slice()
        && ligand.donors.len() == 3
    {
        let current = doc.atoms.iter().map(|a| (a.id, a.position)).collect();
        let mut points = pincer::place(doc, ligand, &current, metal.position, -PI / 2.)?;
        points.insert(metal.id, metal.position);
        return Some(points);
    }
    if ligands.len() < 2 || ligands.iter().any(|ligand| ligand.donors.len() > 4) {
        return None;
    }
    let widest = ligands.iter().map(|l| l.donors.len()).max()?;
    let chelated = ligands.iter().any(|ligand| ligand.donors.len() == 2);
    let step = TAU / sites as f32;
    // Chelates start at the top of a hexagon or on the left of a square.
    let first = match (sites, chelated) {
        _ if widest >= 3 => -PI / 2. - step * (widest - 1) as f32 / 2.,
        (6, _) => 4. * PI / 3.,
        (8, true) => -PI / 2. - step / 2.,
        (5, false) => -PI / 2.,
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
    order_ligands(&mut ligands, reference, center, first - step / 2.);
    if widest >= 2
        && let Some(start) = ligands.iter().position(|l| l.donors.len() == widest)
    {
        ligands.rotate_left(start);
    }

    let bond = doc.drawing_style.bond_length_world;
    // Leave a visible arrow between the metal and donor labels:
    // 80 world units for 42-unit bonds and 10 pt labels.
    let radius = 1.2 * bond + doc.drawing_style.font_size();
    if widest == 1
        && matches!(sites, 4 | 5)
        && let Some(points) = compact(doc, view, metal, &ligands, &current, radius)
    {
        return Some(points);
    }
    let (best, fewest) = fit_ligands(view, |scale| {
        place(
            doc,
            metal,
            &ligands,
            &current,
            first,
            original,
            scale * radius,
        )
    });
    if fewest > 0
        && let Some(simple) = extend_mono(metal, &ligands, &current, radius, 1., None)
        && turns::cost(view, &simple) < fewest
    {
        return Some(simple);
    }
    best
}

/// Try to make space at the branches before lengthening every metal contact.
/// Preserve the cyclic order, including when the input is an existing drawing.
fn compact(
    doc: &Document,
    view: &Document,
    metal: &Atom,
    ligands: &[Ligand],
    current: &Positions,
    radius: f32,
) -> Option<Positions> {
    // The rings grow with the drawing even when the type size stays fixed.
    let radius = radius.max(1.9 * doc.drawing_style.bond_length_world);
    let bulky = |l: &Ligand| l.atoms.len() >= 12;
    let large: Vec<_> = ligands
        .iter()
        .enumerate()
        .filter_map(|(i, l)| bulky(l).then_some(i))
        .collect();
    let center = metal.position;
    let mut points = Positions::from([(metal.id, center)]);
    match (ligands.len(), large.as_slice()) {
        // Opposite donors have room already. Adjacent three-armed donors
        // compete for a corner, so narrow the fans before stretching the
        // smaller ligands. Give each fan a quadrant in either projection.
        (4, &[a, b]) if b - a == 2 => return None,
        (4, [_, _, ..]) | (5, [_, _, _]) => {
            let quadrant = PI / 2.;
            let mut room = 0_f32;
            let mut start = if ligands.len() == 4 {
                -PI / 4.
            } else {
                -PI / 8.
            };
            for ligand in ligands {
                let span = if ligands.len() == 5 && !bulky(ligand) {
                    quadrant / 2.
                } else {
                    quadrant
                };
                let angle = start + span / 2.;
                start += span;
                points.extend(if bulky(ligand) {
                    let to = polar(center, 1.7 * radius, angle);
                    let fan = branches::fan(doc, ligand, current, angle, to, true)?;
                    // At a shared corner the closest atom to the dividing
                    // diagonal sets the clearance needed by the whole fan.
                    let (s, c) = angle.sin_cos();
                    for (&id, p) in &fan {
                        let (x, y) = (p.x - center.x, p.y - center.y);
                        let (along, across) = (x * c + y * s, y * c - x * s);
                        // A radial shift projects onto the diagonal's normal
                        // by 1/√2. Use the same label allowance as the cost.
                        let pad = turns::label_radius(&doc.atom(id)?.element);
                        let gap = 0.5 + std::f32::consts::SQRT_2 * pad;
                        room = room
                            .max(across.abs() - along + gap * doc.drawing_style.bond_length_world);
                    }
                    fan
                } else {
                    monodentate(doc, ligand, current, center, angle, radius)?
                });
            }
            if room > 0.
                && room < 1.5 * doc.drawing_style.bond_length_world
                && turns::cost(view, &points) > 0
            {
                for ligand in ligands.iter().filter(|l| bulky(l)) {
                    let direction = heading(center, *points.get(ligand.donors.first()?)?);
                    for id in &ligand.atoms {
                        let p = points.get_mut(id)?;
                        *p = polar(*p, room, direction);
                    }
                }
            }
        }
        // Put two separated bulky ligands opposite one another. The pair of
        // smaller ligands on the crowded side share the remaining half-plane.
        (5, &[a, b]) => {
            let start = match b - a {
                2 => a,
                3 => b,
                _ => return None,
            };
            // A halide beside an ortho substituent can require more space.
            // Move only the two large ligands out on a second attempt.
            for scale in [1.2, 1.4] {
                for (ligand, degrees) in ligands
                    .iter()
                    .cycle()
                    .skip(start)
                    .zip([-90_f32, 0., 90., 150., 210.])
                {
                    let angle = degrees.to_radians();
                    let reach = radius
                        * match ligand.atoms.len() {
                            1 => 0.75,
                            2..=11 => 0.83,
                            _ => scale,
                        };
                    let [donor] = *ligand.donors.as_slice() else {
                        return None;
                    };
                    // Aim the alkylidene's arm into the gap. Mirror the ray
                    // across the horizontal to give a 120° M=C–R angle on
                    // either side. The ring stays on its external bisector.
                    if !bulky(ligand)
                        && doc.atom(donor)?.element == "C"
                        && doc.bond_between(metal.id, donor)?.1.order == 2
                        && let links = branches::neighbors(doc, ligand)
                        && let Some(&[next]) = links.get(&donor).map(Vec::as_slice)
                        && doc.bond_between(donor, next)?.1.order == 1
                    {
                        let angle = if degrees == 0. { -PI / 6. } else { angle };
                        points.extend(branches::spread(
                            &links,
                            current,
                            donor,
                            polar(center, reach, angle),
                            doc.drawing_style.bond_length_world,
                            &[-angle],
                            None,
                        )?);
                    } else {
                        points.extend(monodentate(doc, ligand, current, center, angle, reach)?);
                    }
                }
                if turns::cost(view, &points) == 0 {
                    return Some(points);
                }
            }
            return None;
        }
        _ => return None,
    }
    (turns::cost(view, &points) == 0).then_some(points)
}

// Try longer contacts for bulky ligands. A stereo assignment fixes the
// directions, but still leaves room to move whole ligands along those rays.
fn fit_ligands(
    view: &Document,
    project: impl Fn(f32) -> Option<Positions>,
) -> (Option<Positions>, usize) {
    let mut best = None;
    let mut fewest = usize::MAX;
    for scale in [1., 1.25, 1.55, 1.9, 2.25] {
        let Some(placed) = project(scale) else {
            continue;
        };
        let count = turns::cost(view, &placed);
        if count < fewest {
            fewest = count;
            best = Some(placed);
        }
        if count == 0 {
            break;
        }
    }
    (best, fewest)
}

fn extend_mono(
    metal: &Atom,
    ligands: &[Ligand],
    current: &Positions,
    radius: f32,
    scale: f32,
    fan: Option<&Document>,
) -> Option<Positions> {
    let mut points = current.clone();
    for ligand in ligands {
        let [id] = *ligand.donors.as_slice() else {
            return None;
        };
        let from = *current.get(&id)?;
        let distance = from.distance(metal.position);
        if distance < 0.01 {
            return None;
        }
        let reach = if ligand.atoms.len() > 2 {
            radius * scale
        } else {
            radius
        };
        let to = metal.position.lerp(from, reach / distance);
        if let Some(doc) = fan
            && ligand.atoms.len() >= 12
            && let Some(arms) = branches::fan(
                doc,
                ligand,
                current,
                heading(metal.position, from),
                to,
                true,
            )
        {
            points.extend(arms);
        } else {
            points.extend(moved(current, &ligand.atoms, from, 0., to)?);
        }
    }
    Some(points)
}

/// Preserve the existing cyclic order even when bond records are reordered.
fn order_ligands(ligands: &mut [Ligand], reference: &Positions, center: Point, start: f32) {
    let direction = |ligand: &Ligand| {
        let (x, y) = ligand
            .donors
            .iter()
            .filter_map(|id| reference.get(id))
            .fold((0., 0.), |(x, y), p| {
                (x + p.x - center.x, y + p.y - center.y)
            });
        (y.atan2(x) - start).rem_euclid(TAU)
    };
    ligands.sort_by(|a, b| direction(a).total_cmp(&direction(b)));
}

/// Put every ligand on its site or sites, going around the metal.
fn place(
    doc: &Document,
    metal: &Atom,
    ligands: &[Ligand],
    current: &Positions,
    first: f32,
    original: Option<&Positions>,
    radius: f32,
) -> Option<Positions> {
    let bond = doc.drawing_style.bond_length_world;
    let mut placed = Positions::from([(metal.id, metal.position)]);
    // Wider fans need a larger sector than lone halides. Keep the cyclic
    // order and leave square, linear and chelated arrangements on their axes.
    let weighted = ligands.len() >= 5
        && ligands.iter().all(|l| l.donors.len() == 1)
        && ligands.iter().any(|l| l.atoms.len() >= 12);
    let width = |l: &Ligand| {
        if weighted {
            match l.atoms.len() {
                0..=3 => 1.,
                4..=10 => 1.4,
                _ => 2.,
            }
        } else {
            l.donors.len() as f32
        }
    };
    let unit = TAU / ligands.iter().map(width).sum::<f32>();
    let mut site = first - 0.5 * unit;
    for ligand in ligands {
        let span = unit * width(ligand);
        let angle = site + span / 2.;
        site += span;
        placed.extend(match *ligand.donors.as_slice() {
            [_] => {
                let reach = if ligand.atoms.len() == 1 || (weighted && ligand.atoms.len() <= 3) {
                    radius.min(2.05 * bond)
                } else {
                    radius
                };
                monodentate(doc, ligand, current, metal.position, angle, reach)?
            }
            [a, b] => chelate(doc, metal, ligand, [a, b], angle, unit / 2., radius)?,
            [_, _, _] => pincer::place(doc, ligand, current, metal.position, angle)
                .or_else(|| tripod::place(doc, metal, ligand, angle, original))?,
            [_, _, _, _] => tripod::place(doc, metal, ligand, angle, original)?,
            _ => return None,
        });
    }
    Some(placed)
}

/// Orient the ligand along its metal-to-donor axis, fanning out
/// independent substituents when the donor has its own branches.
fn monodentate(
    doc: &Document,
    ligand: &Ligand,
    current: &Positions,
    center: Point,
    angle: f32,
    reach: f32,
) -> Option<Positions> {
    let [donor] = *ligand.donors.as_slice() else {
        return None;
    };
    let to = polar(center, reach, angle);
    if let Some(fan) = branches::fan(doc, ligand, current, angle, to, false)
        .or_else(|| branches::carbene(doc, ligand, current, donor, angle, to))
    {
        return Some(fan);
    }
    let from = *current.get(&donor)?;
    if ligand.atoms.len() > 1 && from.distance(center) < 0.1 * doc.drawing_style.bond_length_world {
        return None;
    }
    moved(
        current,
        &ligand.atoms,
        from,
        angle - heading(center, from),
        to,
    )
}

/// The pieces left when the metal is removed.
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
    if let Some(shape) = branches::diphosphine(doc, ligand, donors, metal.position, angle, radius) {
        return Some(shape);
    }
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
    let placed = moved(&shape, &ligand.atoms, middle, angle - outward, to)?;
    Some(branches::biaryl(doc, ligand, donors, &placed, angle).unwrap_or(placed))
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

/// Ring templates carry coordinates in depiction units. Draw the whole
/// ligand in those units before scaling both template and generated bonds.
fn ligand_positions(
    molecule: &molecular::Molecule,
    length: f32,
    regular_large_rings: bool,
    seed: Option<&depict::geometry::Coordinates>,
) -> Option<Positions> {
    let options = depict::Options {
        regular_large_rings,
        use_ring_templates: true,
        ..Default::default()
    };
    let scale = f64::from(length) / options.bond_length;
    let ranks = vec![None; molecule.ids.len()];
    let drawn = depict::compute(&molecule.state, &ranks, seed, options).ok()?;
    Some(
        molecule
            .ids
            .iter()
            .copied()
            .zip(drawn.positions)
            .map(|(id, p)| (id, Point::new((p.x * scale) as f32, (-p.y * scale) as f32)))
            .collect(),
    )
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
    let positions = ligand_positions(&molecule, doc.drawing_style.bond_length_world, false, None)?;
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
    Some(positions)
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
pub(super) fn faults(doc: &Document, positions: &Positions) -> usize {
    let (covered, crossed, _) = conflicts(doc, positions, |_| false);
    covered + crossed
}

fn conflicts(
    doc: &Document,
    positions: &Positions,
    internal_crossing: impl Fn([u64; 4]) -> bool,
) -> (usize, usize, usize) {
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
        .filter_map(|b| {
            let end = *positions.get(&b.b)?;
            if let Some(&start) = positions.get(&b.a) {
                return Some((b.a, b.b, start, end, &[][..]));
            }
            // A grouped line starts at the actual centroid. Its passage
            // through its own ring is intentional.
            let face = &doc.atom(b.a)?.centroid;
            if face.is_empty() {
                return None;
            }
            let mut center = Point::default();
            for id in face {
                let point = positions.get(id)?;
                center = center.offset(point.x / face.len() as f32, point.y / face.len() as f32);
            }
            Some((b.a, b.b, center, end, face.as_slice()))
        })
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
    let (mut crossings, mut internal) = (0, 0);
    for ((a, b, ..), (c, d, ..)) in lines
        .iter()
        .enumerate()
        .flat_map(|(i, first)| lines.iter().skip(i + 1).map(move |second| (first, second)))
        .filter(|((a, b, p, q, first), (c, d, r, s, second))| {
            a != c
                && a != d
                && b != c
                && b != d
                && !(first.contains(c) && first.contains(d))
                && !(second.contains(a) && second.contains(b))
                && side(*p, *q, *r) * side(*p, *q, *s) < 0.
                && side(*r, *s, *p) * side(*r, *s, *q) < 0.
        })
    {
        if internal_crossing([*a, *b, *c, *d]) {
            internal += 1;
        } else {
            crossings += 1;
        }
    }
    let covered = lines
        .iter()
        .flat_map(|line| points.iter().map(move |point| (line, point)))
        .filter(|((a, b, p, q, face), (id, point))| {
            id != a
                && id != b
                && !face.contains(id)
                && crate::graphics::segment_distance(*point, *p, *q) < near / 2.
        })
        .count();
    (overlaps + covered, crossings, internal)
}
