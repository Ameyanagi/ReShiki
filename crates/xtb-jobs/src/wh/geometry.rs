//! Mapped least-squares rigid fits, face selection and Cartesian endpoint placement.
use super::{Site, Species};
use glam::{DMat3, DVec3};
use reshiki_optimize::conformers::horn_rotation;
use reshiki_qcdata::walsh::symmetry::Mirror;

const START: f64 = 3.6;

fn mean(points: impl Iterator<Item = DVec3> + Clone) -> DVec3 {
    points.clone().sum::<DVec3>() / points.count() as f64
}

fn fit(src: &[DVec3], dst: &[DVec3]) -> DMat3 {
    let a = mean(src.iter().copied());
    let b = mean(dst.iter().copied());
    let mut covariance = [[0.; 3]; 3];
    for (p, q) in src.iter().zip(dst) {
        let (u, v) = (*p - a, *q - b);
        for i in 0..3 {
            for j in 0..3 {
                covariance[i][j] += u[i] * v[j];
            }
        }
    }
    DMat3::from_cols_array_2d(&horn_rotation(covariance)).transpose()
}

fn align(
    fragment: &Species,
    product: &Species,
    xyz: &[DVec3],
    face: Option<([usize; 2], DVec3)>,
) -> Result<Vec<(usize, usize, DVec3)>, String> {
    let mobile: Vec<_> = fragment
        .frame
        .positions_angstrom
        .iter()
        .copied()
        .map(DVec3::from)
        .collect();
    let mut pairs = Vec::new();
    for (i, &s) in fragment.sites.iter().enumerate() {
        if matches!(s, Site::Mapped(_)) {
            let j = product
                .sites
                .iter()
                .position(|&k| k == s)
                .ok_or("Missing product atom map")?;
            pairs.push((i, j));
        }
    }
    if pairs.is_empty() {
        return Err("Fragment has no mapped atoms".into());
    }
    let a: Vec<_> = pairs.iter().map(|&(i, _)| mobile[i]).collect();
    let b: Vec<_> = pairs.iter().map(|&(_, j)| xyz[j]).collect();
    let ca = mean(a.iter().copied());
    let cb = mean(b.iter().copied());
    let mut rotations = vec![fit(&a, &b)];
    if let Some(([j, k], approach)) = face {
        let local = |j| pairs.iter().find(|p| p.1 == j).map(|p| mobile[p.0]);
        let axis = (local(k).ok_or("Missing forming site")?
            - local(j).ok_or("Missing forming site")?)
        .try_normalize();
        let target = (xyz[k] - xyz[j]).try_normalize();
        if let (Some(x), Some(u)) = (axis, target) {
            // Rings and alkenes approach along their face normal. Use the
            // mapped core to select the plane first; Hs resolve a linear C=C fit.
            let lateral = |p: DVec3| (p - ca) - x * x.dot(p - ca);
            let widest = |points: &[DVec3]| {
                points
                    .iter()
                    .copied()
                    .map(lateral)
                    .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
            };
            let y = widest(&a)
                .filter(|p| p.length() > 0.1)
                .or_else(|| widest(&mobile))
                .and_then(|v| v.try_normalize());
            let w = (approach - u * u.dot(approach)).try_normalize();
            if let (Some(y), Some(w)) = (y, w) {
                let z = x.cross(y);
                // Use a face only for a planar conjugated core. For a rigid
                // nonplanar fragment the mapped Kabsch fit remains appropriate.
                if a.iter().all(|p| z.dot(*p - ca).abs() < 0.12) {
                    let source = DMat3::from_cols(x, y, z);
                    rotations = [w, -w]
                        .map(|n| DMat3::from_cols(u, n.cross(u), n) * source.transpose())
                        .to_vec();
                }
            }
        }
    }
    let mut best = None;
    for rotation in rotations {
        let moved: Vec<_> = mobile.iter().map(|p| cb + rotation * (*p - ca)).collect();
        let mut assigned = pairs.clone();
        let mut cost = pairs
            .iter()
            .map(|&(i, j)| moved[i].distance_squared(xyz[j]))
            .sum::<f64>();
        for (i, &site) in fragment.sites.iter().enumerate() {
            if !matches!(site, Site::Hydrogen(_)) || fragment.sites[..i].contains(&site) {
                continue;
            }
            let group: Vec<_> = fragment
                .sites
                .iter()
                .enumerate()
                .filter_map(|(i, &s)| (s == site).then_some(i))
                .collect();
            let targets: Vec<_> = product
                .sites
                .iter()
                .enumerate()
                .filter_map(|(i, &s)| (s == site).then_some(i))
                .collect();
            if group.len() != targets.len() {
                return Err("Incompatible mapped hydrogen environments".into());
            }
            // Reuse the TS least-motion assignment within one parent's equivalent Hs.
            let mapping = if group.len() == 1 {
                vec![0]
            } else {
                let hydrogens = vec![1; group.len()];
                let coords = |indices: &[usize], points: &[DVec3]| {
                    indices
                        .iter()
                        .flat_map(|&i| points[i].to_array())
                        .collect::<Vec<_>>()
                };
                reshiki_optimize::ts::least_motion_map(
                    &hydrogens,
                    &coords(&group, &moved),
                    &hydrogens,
                    &coords(&targets, xyz),
                    &vec![None; group.len()],
                )
                .map_err(|e| e.to_string())?
            };
            for (i, j) in group.into_iter().zip(mapping) {
                let target = targets[j];
                cost += moved[i].distance_squared(xyz[target]);
                assigned.push((i, target));
            }
        }
        if best.as_ref().is_none_or(|(old, _)| cost < *old) {
            best = Some((
                cost,
                assigned
                    .into_iter()
                    .map(|(i, j)| (i, j, moved[i]))
                    .collect(),
            ));
        }
    }
    let best: Vec<(usize, usize, DVec3)> = best.unwrap().1;
    // Mapped atoms on one line leave the turn about it free: let the
    // hydrogens set it, so a methyl keeps its rotamer along the scan.
    let axis = a
        .iter()
        .map(|p| *p - ca)
        .max_by(|p, q| p.length_squared().total_cmp(&q.length_squared()))
        .and_then(DVec3::try_normalize);
    let collinear = axis.is_none_or(|x| {
        a.iter()
            .all(|p| (*p - ca - x * x.dot(*p - ca)).length() < 0.1)
    });
    if face.is_some() || !collinear || best.len() == pairs.len() {
        return Ok(best);
    }
    let src: Vec<_> = best.iter().map(|&(i, _, _)| mobile[i]).collect();
    let dst: Vec<_> = best.iter().map(|&(_, j, _)| xyz[j]).collect();
    let (cs, cd) = (mean(src.iter().copied()), mean(dst.iter().copied()));
    let rotation = fit(&src, &dst);
    Ok(best
        .into_iter()
        .map(|(i, j, _)| (i, j, cd + rotation * (mobile[i] - cs)))
        .collect())
}

pub(super) fn place(
    product: &mut Species,
    reactants: [&Species; 2],
    forming: &[[usize; 2]],
) -> Result<Vec<[f64; 3]>, String> {
    let mut xyz = product
        .frame
        .positions_angstrom
        .iter()
        .copied()
        .map(DVec3::from)
        .collect::<Vec<_>>();
    let mut start = vec![[0.; 3]; xyz.len()];
    let mut assigned = vec![false; xyz.len()];
    let mut contacts = forming.to_vec();
    for p in &mut contacts {
        if !reactants[0].sites.contains(&product.sites[p[0]]) {
            p.swap(0, 1);
        }
        if !(0..2).all(|f| reactants[f].sites.contains(&product.sites[p[f]])) {
            return Err("A forming pair must join the two reactants".into());
        }
    }
    let approach = mean(contacts.iter().map(|p| xyz[p[1]] - xyz[p[0]])).try_normalize();
    // Two contacts: the plane that exchanges them. One: a plane along it,
    // through any atom off its line.
    let normals: Vec<DVec3> = match contacts.as_slice() {
        [a, b] => (xyz[a[0]] + xyz[a[1]] - xyz[b[0]] - xyz[b[1]])
            .try_normalize()
            .into_iter()
            .collect(),
        [[p, q]] => {
            let axis = (xyz[*q] - xyz[*p]).normalize_or_zero();
            xyz.iter()
                .map(|v| axis.cross(*v - xyz[*p]))
                .filter(|n| n.length() > 0.1)
                .map(DVec3::normalize)
                .collect()
        }
        _ => vec![],
    };
    let mut reactant_bonds = Vec::new();
    for (f, fragment) in reactants.iter().enumerate() {
        let face = match contacts.as_slice() {
            [a, b] => Some((
                [a[f], b[f]],
                approach.ok_or("Undefined approach direction")?,
            )),
            _ => None,
        };
        let mut indices = vec![0; fragment.sites.len()];
        for (i, j, p) in align(fragment, product, &xyz, face)? {
            indices[i] = j;
            if assigned[j] {
                return Err("Duplicate atom in endpoint mapping".into());
            }
            assigned[j] = true;
            start[j] = p.to_array();
        }
        reactant_bonds.extend(fragment.bonds.iter().map(|&(a, b, order)| {
            let (i, j) = (indices[a], indices[b]);
            (i.min(j), i.max(j), order)
        }));
    }
    if assigned.contains(&false) {
        return Err("Incomplete scan endpoint map".into());
    }
    // The two ends must admit the same isotope-preserving permutation. Average
    // small puckering about the fitting plane that moves atoms least.
    let preserves_bonds = |mirror: &Mirror, bonds: &[(usize, usize, u8)]| {
        bonds.iter().all(|&(a, b, order)| {
            let (i, j) = (mirror.permutation[a], mirror.permutation[b]);
            bonds.contains(&(i.min(j), i.max(j), order))
        })
    };
    let keeps_contacts = |m: &Mirror| match contacts.as_slice() {
        [c] => c.iter().all(|&i| m.permutation[i] == i),
        _ => contacts[1]
            .iter()
            .all(|j| contacts[0].iter().any(|&i| m.permutation[i] == *j)),
    };
    let moved = |m: &Mirror, coords: &[[f64; 3]]| {
        let mut projected = coords.to_vec();
        m.project(&mut projected);
        projected
            .iter()
            .zip(coords)
            .map(|(a, b)| DVec3::from(*a).distance((*b).into()))
            .fold(0., f64::max)
    };
    let product_xyz = &product.frame.positions_angstrom;
    let mirror = normals
        .iter()
        .filter_map(|n| {
            let fit = |coords: &[[f64; 3]]| {
                Mirror::fit(
                    n.to_array(),
                    &product.frame.numbers,
                    &product.frame.isotopes,
                    coords,
                    0.65,
                )
            };
            let (p, r) = (fit(product_xyz)?, fit(&start)?);
            (p.permutation == r.permutation
                && preserves_bonds(&p, &product.bonds)
                && preserves_bonds(&r, &reactant_bonds)
                && keeps_contacts(&p))
            .then(|| (moved(&p, product_xyz).max(moved(&r, &start)), p, r))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some((_, p, r)) = mirror {
        p.project(&mut product.frame.positions_angstrom);
        r.project(&mut start);
    }
    xyz = start.iter().copied().map(DVec3::from).collect();
    // Re-evaluate the approach after projection so translation cannot break a
    // retained mirror, including when the two contacts are exactly parallel.
    let product_xyz = &product.frame.positions_angstrom;
    let approach = mean(
        contacts
            .iter()
            .map(|&[a, b]| DVec3::from(product_xyz[b]) - DVec3::from(product_xyz[a])),
    )
    .try_normalize()
    .ok_or("Undefined approach direction")?;
    separate(&mut xyz, &contacts, approach, |i| {
        reactants[0].sites.contains(&product.sites[i])
    })?;
    Ok(xyz.into_iter().map(|v| v.to_array()).collect())
}

/// Move the `first` atoms and the rest apart along `approach`, half each, until
/// every contact (first atom, other atom) is 3.6 Å long.
pub(super) fn separate(
    xyz: &mut [DVec3],
    contacts: &[[usize; 2]],
    approach: DVec3,
    first: impl Fn(usize) -> bool,
) -> Result<(), String> {
    let deltas: Vec<_> = contacts.iter().map(|p| xyz[p[1]] - xyz[p[0]]).collect();
    let center = mean(deltas.iter().copied());
    let mut direction = approach;
    if let [a, b] = deltas.as_slice()
        && let Some(axis) = (*a - *b).try_normalize().filter(|_| a.distance(*b) > 1e-7)
    {
        direction = (approach - axis * axis.dot(approach))
            .try_normalize()
            .ok_or("Cannot place the contacts face to face")?;
    }
    let lateral = deltas[0] - center;
    let radius = START * START - lateral.length_squared() + direction.dot(lateral).powi(2);
    if radius <= 0. {
        return Err("Mapped contact sites are too far apart for 3.6 Å".into());
    }
    let shift = direction * (radius.sqrt() - direction.dot(lateral)) - center;
    if deltas
        .iter()
        .any(|d| ((*d + shift).length() - START).abs() > 1e-5)
    {
        return Err("Unable to place all contacts at 3.6 Å".into());
    }
    for (i, p) in xyz.iter_mut().enumerate() {
        *p += if first(i) { -0.5 * shift } else { 0.5 * shift };
    }
    Ok(())
}
