//! Orient porphyrins rigidly. Restrict changes to ring contours to complete,
//! unsubstituted repeats so they cannot detach substituents or flip E/Z bonds.
use super::{Point3, State};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub(super) fn refined(
    state: &State,
    indices: &[usize],
    points: &[Point3],
    length: f64,
) -> Option<Vec<Point3>> {
    let local = |i| indices.binary_search(&i).ok();
    let atom = |i: usize| state.graph.atoms.get(i);
    let element = |i| atom(i).map(|a| a.atomic_number);
    let ring = state.rings.atoms.iter().find(|ring| {
        ring.len() >= super::MACROCYCLE && ring.first().is_some_and(|&i| local(i).is_some())
    })?;
    if let Some(core) = super::layout_refinement::porphyrin(state, ring) {
        let (a, b) = core.axis;
        // Turn the entire CoordGen drawing until opposite core nitrogens lie
        // on the nearest horizontal or vertical axis. Keep its shape intact.
        let (a, b) = (points.get(local(a)?)?, points.get(local(b)?)?);
        let angle = (b.y - a.y).atan2(b.x - a.x);
        let turn = (angle / FRAC_PI_2).round() * FRAC_PI_2 - angle;
        let (sin, cos) = turn.sin_cos();
        let mut result = points.to_vec();
        for p in &mut result {
            (p.x, p.y) = (cos * p.x - sin * p.y, sin * p.x + cos * p.y);
        }
        return Some(result);
    }
    let size = ring.len();
    let extra = indices.len().checked_sub(size)?;
    if !matches!((size, extra), (_, 1) | (12 | 15, 0) | (18, 8))
        || indices
            .iter()
            .any(|&i| atom(i).is_none_or(|a| a.charge != 0))
    {
        return None;
    }
    let dibenzo = extra == 8;
    let mut carbonyl = None;
    let mut edges = 0;
    for bond in &state.graph.bonds {
        if local(bond.a).is_none() {
            continue;
        }
        edges += 1;
        if bond.order == 1 || (dibenzo && bond.aromatic) {
            continue;
        }
        let (c, o) = if element(bond.a) == Some(6) {
            (bond.a, bond.b)
        } else {
            (bond.b, bond.a)
        };
        if extra != 1
            || bond.order != 2
            || element(c) != Some(6)
            || element(o) != Some(8)
            || !ring.contains(&c)
            || ring.contains(&o)
        {
            return None;
        }
        carbonyl = Some((c, o));
    }
    if edges != indices.len() + if dibenzo { 2 } else { 0 } {
        return None;
    }
    // On an otherwise unsubstituted lactone the same CoordGen contour can
    // start at any ring atom. Put the ester at its most prominent corner.
    if extra == 1 {
        let (c, o) = carbonyl?;
        let ester = ring.iter().copied().find(|&i| element(i) == Some(8))?;
        if ring.iter().any(|&i| i != ester && element(i) != Some(6))
            || !state
                .graph
                .bonds
                .iter()
                .any(|b| (b.a, b.b) == (c, ester) || (b.b, b.a) == (c, ester))
        {
            return None;
        }
        let mut contour: Vec<_> = ring
            .iter()
            .map(|&i| points.get(local(i)?).copied())
            .collect::<Option<_>>()?;
        let x = contour.iter().map(|p| p.x).sum::<f64>() / size as f64;
        let y = contour.iter().map(|p| p.y).sum::<f64>() / size as f64;
        let (peak, p) = contour.iter().enumerate().max_by(|(_, a), (_, b)| {
            (a.x - x)
                .hypot(a.y - y)
                .total_cmp(&(b.x - x).hypot(b.y - y))
        })?;
        // Rotate the exterior bisector straight up. Only single bonds lie
        // on this perimeter, and the carbonyl is its only substituent.
        let prev = contour.get((peak + size - 1) % size)?;
        let next = contour.get((peak + 1) % size)?;
        let (dx, dy) = (2. * p.x - prev.x - next.x, 2. * p.y - prev.y - next.y);
        let (sin, cos) = dx.atan2(dy).sin_cos();
        contour.rotate_left(peak);
        contour.rotate_right(ring.iter().position(|&i| i == c)?);
        let mut result = points.to_vec();
        for (&i, p) in ring.iter().zip(contour) {
            *result.get_mut(local(i)?)? = Point3 {
                x: (p.x - x) * cos - (p.y - y) * sin,
                y: (p.x - x) * sin + (p.y - y) * cos,
                z: 0.,
            };
        }
        let mut oxygen = *result.get(local(c)?)?;
        oxygen.y += length;
        *result.get_mut(local(o)?)? = oxygen;
        return Some(result);
    }

    let mut ring = ring.clone();
    let start = ring
        .iter()
        .zip(ring.iter().cycle().skip(1))
        .position(|(&i, &j)| {
            element(i) == Some(8) && (!dibenzo || atom(j).is_some_and(|a| a.aromatic))
        })?;
    ring.rotate_left(start);
    // One outward bridge per sector. Distribute the turn needed to close
    // the ring equally among its three bond angles, starting from 120°.
    let sector = TAU / (size / 3) as f64;
    let bend = (2. * PI / 3. + sector) / 3.;
    let radius = (1. + 2. * bend.cos()) / (2. * (sector / 2.).sin());
    let outer = radius * (sector / 2.).cos() + bend.sin();
    let first = if dibenzo {
        0. // The two shared C–C bonds stand vertically, on the same horizontal axis.
    } else {
        FRAC_PI_2 - sector / 2. // One oxygen at the top.
    };
    let mut result = vec![None; indices.len()];
    for (k, &[corner, a, b]) in ring.as_chunks::<3>().0.iter().enumerate() {
        if [element(corner)?, element(a)?, element(b)?] != [8, 6, 6] {
            return None;
        }
        let angle = first - k as f64 * sector;
        let (sin, cos) = angle.sin_cos();
        let point = |r: f64, t: f64| Point3 {
            x: length * (r * cos + t * sin),
            y: length * (r * sin - t * cos),
            z: 0.,
        };
        *result.get_mut(local(corner)?)? = Some(point(
            radius * (sector / 2.).cos(),
            -radius * (sector / 2.).sin(),
        ));
        *result.get_mut(local(a)?)? = Some(point(outer, -0.5));
        *result.get_mut(local(b)?)? = Some(point(outer, 0.5));
        if dibenzo && k.is_multiple_of(3) {
            let mut hex = state
                .rings
                .atoms
                .iter()
                .find(|r| r.len() == 6 && r.contains(&a) && r.contains(&b))?
                .clone();
            let start = hex.iter().position(|&i| i == a)?;
            hex.rotate_left(start);
            if hex.get(1) == Some(&b) {
                hex.get_mut(1..)?.reverse();
            }
            let &[_, h, i, j, l, end] = hex.as_slice() else {
                return None;
            };
            if end != b
                || hex
                    .iter()
                    .any(|&i| !atom(i).is_some_and(|a| a.aromatic && a.atomic_number == 6))
            {
                return None;
            }
            let width = 3_f64.sqrt();
            for (id, r, t) in [
                (h, width / 2., -1.),
                (i, width, -0.5),
                (j, width, 0.5),
                (l, width / 2., 1.),
            ] {
                *result.get_mut(local(id)?)? = Some(point(outer + r, t));
            }
        }
    }
    result.into_iter().collect()
}
