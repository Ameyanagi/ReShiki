//! Preserve the drawn cis/trans arrangement of an unbranched, mirror-symmetric
//! carbon skeleton when generating a fresh 3D structure. Transport the force
//! field's C–H vectors with the local bonding frame before xTB optimization.
use glam::{DMat3, DVec3};
use reshiki_model::{
    document::Document,
    science::{self, Launch},
};
use reshiki_qcdata::walsh::symmetry::Mirror;

fn axes(x: DVec3, y: DVec3) -> Option<DMat3> {
    let x = x.try_normalize()?;
    let z = x.cross(y).try_normalize()?;
    Some(DMat3::from_cols(x, z.cross(x), z))
}

pub(super) fn from_drawing(
    doc: &Document,
    launch: &Launch,
    forming: &[[u32; 2]],
) -> Option<Vec<[f64; 3]>> {
    let [a, b] = forming else { return None };
    let f = &launch.frame;
    let carbon: Vec<_> = launch
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, id)| Some((i, doc.atom((*id)?)?)))
        .collect();
    if carbon
        .iter()
        .any(|(_, c)| c.element != "C" || c.stereo.is_some() || c.depth != 0. || c.isotope != 0)
        || doc.bonds.iter().any(|bond| {
            carbon.iter().any(|(_, c)| c.id == bond.a)
                && (bond.stereo.is_some() || bond.display != "plain")
        })
        || f.numbers.iter().any(|&z| z != 1 && z != 6)
    {
        return None;
    }
    let mm: Vec<_> = f
        .positions_angstrom
        .iter()
        .copied()
        .map(DVec3::from)
        .collect();
    let mut xyz = mm.clone();
    for &(i, c) in &carbon {
        xyz[i] = DVec3::new(c.position.x.into(), c.position.y.into(), 0.);
    }
    let pairs = science::frame_bonds(doc, &launch.atoms).ok()?;
    let mut neighbors = vec![Vec::new(); xyz.len()];
    let (mut paper, mut angstrom) = (0., 0.);
    for (i, j, _) in pairs {
        neighbors[i].push(j);
        neighbors[j].push(i);
        if f.numbers[i] == 6 && f.numbers[j] == 6 {
            paper += xyz[i].distance(xyz[j]);
            angstrom += mm[i].distance(mm[j]);
        }
    }
    if paper <= 0. || angstrom <= 0. {
        return None;
    }
    let origin = xyz[carbon.first()?.0];
    for &(i, _) in &carbon {
        xyz[i] = (xyz[i] - origin) * (angstrom / paper);
    }
    let center = |pair: &[u32; 2]| {
        let sites: Vec<_> = carbon
            .iter()
            .filter(|(_, c)| pair.contains(&c.map_num))
            .map(|(i, _)| xyz[*i])
            .collect();
        (!sites.is_empty()).then(|| sites.iter().sum::<DVec3>() / sites.len() as f64)
    };
    let normal = (center(a)? - center(b)?).try_normalize()?;
    // Only apply a drawing-plane seed when that drawing exchanges the contacts.
    let heavy: Vec<_> = carbon.iter().map(|(i, _)| xyz[*i].to_array()).collect();
    Mirror::fit(normal.to_array(), &vec![6; heavy.len()], &[], &heavy, 0.03)?;
    for &(i, _) in &carbon {
        let (cs, hs): (Vec<_>, Vec<_>) = neighbors[i]
            .iter()
            .copied()
            .partition(|&j| f.numbers[j] == 6);
        // Branched centres and terminal methyl torsions keep the generated conformer.
        let (source, target) = match cs.as_slice() {
            [j, k] => {
                let bond = |p: &[DVec3], j: usize| (p[j] - p[i]).try_normalize();
                let basis =
                    |p: &[DVec3]| axes(bond(p, *j)? + bond(p, *k)?, bond(p, *j)? - bond(p, *k)?);
                (basis(&mm)?, basis(&xyz)?)
            }
            [j] if hs.len() == 2 => (
                axes(mm[*j] - mm[i], mm[hs[0]] - mm[hs[1]])?,
                axes(xyz[*j] - xyz[i], DVec3::Z.cross(xyz[*j] - xyz[i]))?,
            ),
            _ => return None,
        };
        for h in hs {
            xyz[h] = xyz[i] + target * source.transpose() * (mm[h] - mm[i]);
        }
    }
    let mut positions: Vec<_> = xyz.into_iter().map(|p| p.to_array()).collect();
    let mirror = Mirror::fit(normal.to_array(), &f.numbers, &f.isotopes, &positions, 0.4)?;
    mirror.project(&mut positions);
    Some(positions)
}
