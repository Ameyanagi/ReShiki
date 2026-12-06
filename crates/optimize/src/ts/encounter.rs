//! Two molecules placed as an encounter complex for a bimolecular step.

use crate::model_hessian::covalent_radius;

use super::endpoint::{bonds_prevalidated, canonical_pairs};
use super::{TsError, validate_geometry};

/// The forming pair starts this many covalent-radius sums apart, a little
/// beyond the 2.0 that [`super::prepare_reactive_start`] pulls it to.
const PLACED_RADIUS_FACTOR: f64 = 2.5;
/// Turns of the moved molecule about the approach axis that are tried.
const SPINS: usize = 12;
/// No other contact may come closer than this many covalent-radius sums.
const MIN_CLEARANCE: f64 = 1.;
/// Score per covalent-radius sum that another forming pair comes closer.
const PAIR_REWARD: f64 = 0.25;

type Vector = [f64; 3];

/// Place molecule B (atoms `split..`) against molecule A (atoms `..split`)
/// for the first forming pair that joins them, pairs sorted by atom index.
/// Coordinates are in bohr, each molecule in its own frame; pairs use the
/// combined zero-based numbering.
///
/// One molecule stays where it is: the one whose reacting atom loses a bond
/// (`break_`), else the larger, else A. The other turns its reacting atom's
/// open side toward it and sits on the approach line, its reacting atom
/// 2.5 covalent-radius sums from the fixed one's:
/// - opposite the bond the fixed atom loses: SN2 backside attack, or a base
///   beyond a transferred proton on the donor–H line;
/// - else away from the fixed atom's neighbours.
///
/// The moved molecule then takes the best of 12 turns about that line: the
/// one whose closest contact other than a forming pair is farthest, measured
/// in covalent-radius sums, less a quarter of the sums between the atoms of
/// any other forming pair, so a second new bond starts near (Diels–Alder).
/// Every contact but a forming pair keeps at least one sum. If no turn does, a centre that loses no
/// bond is approached from its other face; if that fails too, it is an
/// error. Neither molecule's own geometry changes.
pub fn encounter_complex(
    numbers: &[u8],
    positions: &[f64],
    split: usize,
    form: &[(usize, usize)],
    break_: &[(usize, usize)],
) -> Result<Vec<f64>, TsError> {
    validate_geometry(numbers, positions)?;
    if !(1..numbers.len()).contains(&split) {
        return Err(TsError::Invalid(
            "an encounter complex needs two molecules".into(),
        ));
    }
    let form = canonical_pairs(form, numbers.len())?;
    let break_ = canonical_pairs(break_, numbers.len())?;
    let Some((a, b)) = form.iter().copied().find(|&(a, b)| a < split && b >= split) else {
        return Err(TsError::Invalid(
            "no forming bond joins the two molecules".into(),
        ));
    };
    let partner = |atom: usize| {
        break_.iter().find_map(|&(x, y)| match atom {
            _ if x == atom => Some(y),
            _ if y == atom => Some(x),
            _ => None,
        })
    };
    let (a_side, b_side) = (0..split, split..numbers.len());
    let b_fixed = match (partner(a), partner(b)) {
        (None, Some(_)) => true,
        (Some(_), _) => false,
        (None, None) => b_side.len() > a_side.len(),
    };
    let (fixed, moved, fixed_side, moved_side) = if b_fixed {
        (b, a, b_side, a_side)
    } else {
        (a, b, a_side, b_side)
    };
    let at =
        |i: usize| -> Vector { [positions[3 * i], positions[3 * i + 1], positions[3 * i + 2]] };
    let open = |atom: usize, side: std::ops::Range<usize>| -> Vector {
        // Away from the bond this atom loses, else from its neighbours.
        if let Some(lost) = partner(atom).filter(|p| side.contains(p)) {
            return unit(sub(at(atom), at(lost)));
        }
        let start = side.start;
        let bonds = bonds_prevalidated(&numbers[side.clone()], &positions[3 * start..3 * side.end]);
        let neighbours: Vec<Vector> = bonds
            .iter()
            .filter_map(|&(x, y)| match atom - start {
                local if local == x => Some(y),
                local if local == y => Some(x),
                _ => None,
            })
            .map(|n| unit(sub(at(atom), at(start + n))))
            .collect();
        let away = neighbours.iter().fold([0.; 3], |sum, v| add(sum, *v));
        if norm(away) > 0.1 {
            unit(away)
        } else if let [first, second, ..] = neighbours[..]
            && norm(cross(first, second)) > 0.1
        {
            // Balanced neighbours in a plane: off the plane.
            unit(cross(first, second))
        } else if let [first, ..] = neighbours[..] {
            // One neighbour, or two opposite (CO₂): off the line.
            unit(perpendicular(first))
        } else {
            [0., 0., 1.]
        }
    };
    let reach =
        PLACED_RADIUS_FACTOR * (covalent_radius(numbers[fixed]) + covalent_radius(numbers[moved]));
    let ratio = |x: usize, y: usize, p: Vector, q: Vector| {
        norm(sub(p, q)) / (covalent_radius(numbers[x]) + covalent_radius(numbers[y]))
    };
    let forming = |x: usize, y: usize| form.contains(&(x.min(y), x.max(y)));
    // The best turn on one face, if any keeps its clearance.
    let place = |approach: Vector| {
        let target = add(at(fixed), scale(approach, reach));
        // Turn the moved molecule's open side toward the fixed atom.
        let facing = align(open(moved, moved_side.clone()), scale(approach, -1.));
        let placed: Vec<Vector> = moved_side
            .clone()
            .map(|i| add(target, facing(sub(at(i), at(moved)))))
            .collect();
        (0..SPINS)
            .map(|k| {
                let angle = std::f64::consts::TAU * k as f64 / SPINS as f64;
                let turned: Vec<Vector> = placed
                    .iter()
                    .map(|&p| add(target, rotate(sub(p, target), approach, angle)))
                    .collect();
                let (mut closest, mut pairs) = (f64::INFINITY, 0.);
                for (i, &p) in moved_side.clone().zip(&turned) {
                    for o in fixed_side.clone().filter(|&o| (i, o) != (moved, fixed)) {
                        // Another forming pair is drawn in, not kept clear.
                        let r = ratio(i, o, p, at(o));
                        if forming(i, o) {
                            pairs += r;
                        } else {
                            closest = closest.min(r);
                        }
                    }
                }
                (closest, closest - PAIR_REWARD * pairs, turned)
            })
            .filter(|(closest, ..)| *closest >= MIN_CLEARANCE)
            .fold(
                None,
                |best: Option<(f64, Vec<Vector>)>, (_, score, turned)| match best {
                    Some((top, _)) if top >= score => best,
                    _ => Some((score, turned)),
                },
            )
            .map(|(_, turned)| turned)
    };
    let approach = open(fixed, fixed_side.clone());
    let leaves = partner(fixed).is_some_and(|p| fixed_side.contains(&p));
    let best = place(approach)
        .or_else(|| (!leaves).then(|| place(scale(approach, -1.))).flatten())
        .ok_or_else(|| {
            TsError::Invalid(if leaves {
                "the other molecule crowds the only side the reacting atom can be reached from"
                    .into()
            } else {
                "the other molecule crowds the reacting atom on both sides".into()
            })
        })?;
    let mut result = positions.to_vec();
    for (i, p) in moved_side.zip(best) {
        result[3 * i..3 * i + 3].copy_from_slice(&p);
    }
    Ok(result)
}

fn add(a: Vector, b: Vector) -> Vector {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: Vector, b: Vector) -> Vector {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: Vector, s: f64) -> Vector {
    a.map(|v| v * s)
}

fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm(a: Vector) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: Vector) -> Vector {
    let length = norm(a);
    if length > 0. {
        scale(a, 1. / length)
    } else {
        [0., 0., 1.]
    }
}

/// A unit vector at right angles to `a`.
fn perpendicular(a: Vector) -> Vector {
    let axis = if a[0].abs() < 0.9 {
        [1., 0., 0.]
    } else {
        [0., 1., 0.]
    };
    cross(a, axis)
}

/// `v` turned by `angle` about the unit `axis` (Rodrigues).
fn rotate(v: Vector, axis: Vector, angle: f64) -> Vector {
    let (sin, cos) = angle.sin_cos();
    add(
        add(scale(v, cos), scale(cross(axis, v), sin)),
        scale(axis, dot(axis, v) * (1. - cos)),
    )
}

/// The rotation taking the unit `from` onto the unit `to`.
fn align(from: Vector, to: Vector) -> impl Fn(Vector) -> Vector {
    let axis = cross(from, to);
    let (axis, angle) = if norm(axis) > 1e-9 {
        (unit(axis), norm(axis).atan2(dot(from, to)))
    } else if dot(from, to) > 0. {
        ([0., 0., 1.], 0.)
    } else {
        (unit(perpendicular(from)), std::f64::consts::PI)
    };
    move |v| rotate(v, axis, angle)
}

#[cfg(test)]
mod tests;
