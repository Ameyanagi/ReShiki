//! Local η5-ring coordinates from connectivity. Bulky adjacent substituents
//! can splay and rotate about their spokes without moving the metal core.
use super::*;
use crate::models3d::CoordinationLigand;

#[derive(Clone, Copy)]
enum Group {
    H,
    Methyl(u64),
    TertButyl(u64, [u64; 3]),
}

pub(super) struct Ligand {
    anchor: u64,
    sites: [(u64, Group); 5],
    hydrogens: HashMap<u64, Vec<u64>>,
}

pub(super) fn ligands(doc: &Document, faces: [CoordinationLigand; 2]) -> Option<[Ligand; 2]> {
    let mut ligands = Vec::new();
    for face in faces {
        if doc.atom(face.anchor)?.charge != 0 {
            return None;
        }
        let mut hydrogens = HashMap::<u64, Vec<u64>>::new();
        for (id, parent) in face.hydrogens {
            let h = doc.atom(id)?;
            if h.charge != 0 || h.explicit_h != 0 {
                return None;
            }
            hydrogens.entry(parent).or_default().push(id);
        }
        let check_h = |id, expected| {
            let atom = doc.atom(id)?;
            let drawn = hydrogens.get(&id).map_or(0, Vec::len);
            if drawn > expected
                || ((atom.explicit_h != 0 || atom.no_implicit)
                    && drawn + usize::try_from(atom.explicit_h).ok()? != expected)
            {
                return None;
            }
            Some(())
        };
        let mut sites = Vec::new();
        for carbon in face.ring {
            let attached = |id| doc.bond_between(carbon, id).is_some();
            let group = if let Some(&(root, methyls)) =
                face.tert_butyls.iter().find(|(id, _)| attached(*id))
            {
                check_h(carbon, 0)?;
                check_h(root, 0)?;
                if doc.atom(root)?.charge != 0 {
                    return None;
                }
                for methyl in methyls {
                    check_h(methyl, 3)?;
                    if doc.atom(methyl)?.charge != 0 {
                        return None;
                    }
                }
                Group::TertButyl(root, methyls)
            } else if let Some(&id) = face.methyls.iter().find(|&&id| attached(id)) {
                check_h(carbon, 0)?;
                check_h(id, 3)?;
                if doc.atom(id)?.charge != 0 {
                    return None;
                }
                Group::Methyl(id)
            } else {
                check_h(carbon, 1)?;
                Group::H
            };
            sites.push((carbon, group));
        }
        ligands.push(Ligand {
            anchor: face.anchor,
            sites: sites.try_into().ok()?,
            hydrogens,
        });
    }
    ligands.try_into().ok()
}

#[derive(Default)]
struct Placement {
    carbons: Vec<(u64, V)>,
    // Parent carbon, followed by its H positions in drawing order.
    hydrogens: Vec<(u64, V)>,
}

impl Placement {
    fn methyl(&mut self, id: u64, position: V, axis: V, u: V, v: V) {
        self.carbons.push((id, position));
        for direction in tetrahedron(axis, u, v) {
            self.hydrogens
                .push((id, add(position, scale(direction, 1.09))));
        }
    }

    fn contacts(&self) -> impl Iterator<Item = (V, f64)> + '_ {
        self.carbons
            .iter()
            .map(|&(_, p)| (p, 1.5))
            .chain(self.hydrogens.iter().map(|&(_, p)| (p, 1.0)))
    }
}

// Three outgoing bonds with a tetrahedral angle to the incoming bond.
fn tetrahedron(axis: V, u: V, v: V) -> [V; 3] {
    std::array::from_fn(|i| {
        let a = TAU * i as f64 / 3.;
        add(
            scale(axis, 1. / 3.),
            scale(
                add(scale(u, a.cos()), scale(v, a.sin())),
                (8_f64 / 9.).sqrt(),
            ),
        )
    })
}

#[allow(clippy::indexing_slicing)] // All site indices are modulo the five-membered ring.
pub(super) fn place_ligand(
    ligand: &Ligand,
    center: V,
    axis: V,
    hint: impl Fn(u64) -> Option<V>,
    positions: &mut HashMap<u64, V>,
    folded: &mut Vec<Hydrogen>,
) {
    let hints: Vec<_> = ligand
        .sites
        .iter()
        .enumerate()
        .filter_map(|(i, &(id, _))| Some((sub(hint(id)?, hint(ligand.anchor)?), i)))
        .collect();
    let (u, v, _) = fit_circle(axis, &hints, 5);
    let normal = cross(u, v);
    let bulky = |i: usize| matches!(ligand.sites[i % 5].1, Group::TertButyl(..));
    let crowded = (0..5).any(bulky);
    let options: [Vec<Placement>; 5] = std::array::from_fn(|i| {
        let (id, group) = ligand.sites[i];
        let angle = TAU * i as f64 / 5.;
        let radial = |a: f64| add(scale(u, a.cos()), scale(v, a.sin()));
        let carbon = add(center, scale(radial(angle), 1.20));
        positions.insert(id, carbon);
        // Splay a spoke away from its bulky neighbour when one side is free.
        let splay =
            f64::from(i32::from(bulky(i + 4)) - i32::from(bulky(i + 1))) * 10_f64.to_radians();
        let spoke = radial(angle + splay);
        if let Group::Methyl(methyl) = group
            && !crowded
        {
            let h_hints: Vec<_> = ligand
                .hydrogens
                .get(&methyl)
                .into_iter()
                .flatten()
                .enumerate()
                .filter_map(|(i, id)| Some((sub(hint(*id)?, hint(methyl)?), i)))
                .collect();
            let (hu, hv, _) = fit_circle(spoke, &h_hints, 3);
            let mut placement = Placement::default();
            placement.methyl(methyl, add(carbon, scale(spoke, 1.49)), spoke, hu, hv);
            return vec![placement];
        }
        // Eight phases span the 120° period of a threefold rotor.
        let phases = if matches!(group, Group::H) { 1 } else { 8 };
        (0..phases)
            .map(|step| {
                let phase = step as f64 * TAU / 24.;
                let face = add(
                    scale(normal, phase.cos()),
                    scale(cross(normal, spoke), phase.sin()),
                );
                let side = cross(spoke, face);
                let mut placement = Placement::default();
                match group {
                    Group::H => placement
                        .hydrogens
                        .push((id, add(carbon, scale(radial(angle), 1.08)))),
                    Group::Methyl(methyl) => {
                        placement.methyl(methyl, add(carbon, scale(spoke, 1.49)), spoke, face, side)
                    }
                    Group::TertButyl(root, methyls) => {
                        let quaternary = add(carbon, scale(spoke, 1.53));
                        placement.carbons.push((root, quaternary));
                        for (methyl, d) in methyls.into_iter().zip(tetrahedron(spoke, face, side)) {
                            // Stagger the methyl hydrogens relative to the Cp–C bond.
                            let tangent = scale(cross(spoke, d), (9_f64 / 8.).sqrt());
                            placement.methyl(
                                methyl,
                                add(quaternary, scale(d, 1.53)),
                                d,
                                cross(d, tangent),
                                tangent,
                            );
                        }
                    }
                }
                placement
            })
            .collect()
    });
    let best = if crowded {
        least_crowded(&options)
    } else {
        [0; 5]
    };
    for (i, variants) in options.into_iter().enumerate() {
        let placement = &variants[best[i]];
        positions.extend(placement.carbons.iter().copied());
        for group in placement.hydrogens.chunk_by(|a, b| a.0 == b.0) {
            let parent = group[0].0;
            let mut drawn = ligand.hydrogens.get(&parent).into_iter().flatten();
            for &(_, xyz) in group {
                if let Some(id) = drawn.next() {
                    positions.insert(*id, xyz);
                } else {
                    folded.push(Hydrogen {
                        parent,
                        xyz: xyz.map(|x| x as f32),
                    });
                }
            }
        }
    }
}

// Only adjacent ring sites can interact at these bond lengths. Cache their
// closest scaled contacts, then maximize the worst contact around the cycle.
// At most 8^5 assignments, independent of how many hydrogens were folded.
#[allow(clippy::indexing_slicing)] // Each site contributes one or eight phase choices.
fn least_crowded(options: &[Vec<Placement>; 5]) -> [usize; 5] {
    let mut clearance = [[[f64::INFINITY; 8]; 8]; 5];
    for i in 0..5 {
        for (a, left) in options[i].iter().enumerate() {
            for (b, right) in options[(i + 1) % 5].iter().enumerate() {
                for (p, r) in left.contacts() {
                    for (q, s) in right.contacts() {
                        let d = sub(p, q);
                        clearance[i][a][b] = clearance[i][a][b].min(dot(d, d) / (r + s).powi(2));
                    }
                }
            }
        }
    }
    let mut best = [0; 5];
    let mut max = 0.;
    for mut index in 0..options.iter().map(Vec::len).product::<usize>() {
        let choice = std::array::from_fn(|i| {
            let n = options[i].len();
            let k = index % n;
            index /= n;
            k
        });
        let score = (0..5)
            .map(|i| clearance[i][choice[i]][choice[(i + 1) % 5]])
            .fold(f64::INFINITY, f64::min);
        if score > max {
            best = choice;
            max = score;
        }
    }
    best
}
