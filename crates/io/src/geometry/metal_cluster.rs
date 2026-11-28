//! Topology-based starts for fixed η5 Cp/Cp* diruthenium hydride drawings.
//! These metric templates are starting guesses for a quantum refinement;
//! no ordinary valence model or UFF haptic parameters are asserted.
use super::Error;
use crate::{
    attachments::Kind,
    document::Document,
    models3d::{ForceField, Hydrogen, Model3d, Placed},
};
use std::collections::{HashMap, HashSet};
use std::f64::consts::TAU;

type V = [f64; 3];

struct Substituent {
    carbon: u64,
    methyl: Option<u64>,
    hydrogens: Vec<u64>,
    folded: usize,
}

struct Ligand {
    anchor: u64,
    ring: Vec<u64>,
    substituents: Vec<Substituent>,
}

struct Cluster {
    metals: [u64; 2],
    ligands: [Ligand; 2],
    bridges: Vec<u64>,
}

/// Build an approximate physical starting model for a fixed η5 Cp/Cp* Ru₂
/// core with two to four explicitly drawn bridging hydrides. Each ring may
/// be Cp or Cp*, with folded or explicit ligand hydrogens. The ring-centre
/// anchors remain source links and never become physical calculation atoms.
///
/// Retained depth guides the orientation and ligand/hydride phases. Flat
/// drawings receive nonplanar rings and a separated hydride core. This path
/// is pure Rust and does not claim force-field or quantum minimization.
/// Ordinary drawings bypass this optional path. Unsupported haptic chemistry
/// returns `None`, leaving ordinary generation policy to the caller. Haptic
/// candidates with invalid documents or ambiguous selections return an error.
pub fn starting_model(source: &Document, selection: &[u64]) -> Result<Option<Model3d>, Error> {
    if !source
        .atoms
        .iter()
        .any(|a| a.attachment == Some(Kind::MultiCenter))
    {
        return Ok(None);
    }
    source.validate().map_err(Error::Invalid)?;
    let selected = super::component(source, selection)?;
    let Some(cluster) = recognize(source, &selected) else {
        return Ok(None);
    };
    let units = f64::from(source.drawing_style.molecular_units_per_angstrom());
    let hint = |id| {
        source.atom(id).map(|a| {
            [
                f64::from(a.position.x) / units,
                -f64::from(a.position.y) / units,
                f64::from(a.depth) / units,
            ]
        })
    };
    let [left, right] = cluster.metals;
    let left_hint = hint(left).ok_or(Error::Coordinates("Missing cluster metal"))?;
    let right_hint = hint(right).ok_or(Error::Coordinates("Missing cluster metal"))?;
    // Coincident drawn metals still have a determinate topology and can be
    // seeded along the screen's horizontal axis.
    let axis = unit(sub(right_hint, left_hint)).unwrap_or([1., 0., 0.]);
    let middle_hint = scale(add(left_hint, right_hint), 0.5);
    // Ru–Ru 2.45 Å, Ru–Cp-centroid 1.80 Å and ring C–C 1.41 Å
    // give Ru–C 2.16 Å. Four shared H at Ru–H 1.76 Å fit around the
    // metal axis without collapsing into a two-dimensional seed.
    let metal_half = 2.45 / 2.;
    let mut positions = HashMap::from([
        (left, scale(axis, -metal_half)),
        (right, scale(axis, metal_half)),
    ]);
    let mut folded = Vec::new();
    for (ligand, sign) in cluster.ligands.iter().zip([-1., 1.]) {
        let center = scale(axis, sign * (metal_half + 1.80));
        let hints: Vec<_> = ligand
            .ring
            .iter()
            .enumerate()
            .filter_map(|(i, id)| Some((sub(hint(*id)?, hint(ligand.anchor)?), i)))
            .collect();
        let (u, v, _) = fit_circle(axis, &hints, 5);
        for (i, substituent) in ligand.substituents.iter().enumerate() {
            let angle = TAU * i as f64 / 5.;
            let radial = add(scale(u, angle.cos()), scale(v, angle.sin()));
            let carbon = add(center, scale(radial, 1.20));
            positions.insert(substituent.carbon, carbon);
            let parent = substituent.methyl.unwrap_or(substituent.carbon);
            let parent_position = if let Some(methyl) = substituent.methyl {
                let position = add(carbon, scale(radial, 1.49));
                positions.insert(methyl, position);
                position
            } else {
                carbon
            };
            let methyl = substituent.methyl.is_some();
            let count = if methyl { 3 } else { 1 };
            let h_hints: Vec<_> = substituent
                .hydrogens
                .iter()
                .enumerate()
                .filter_map(|(i, id)| Some((sub(hint(*id)?, hint(parent)?), i)))
                .collect();
            let (hu, hv, _) = fit_circle(radial, &h_hints, count);
            let hydrogens = (0..count).map(|i| {
                let direction = if methyl {
                    let angle = TAU * i as f64 / 3.;
                    add(
                        scale(radial, 1. / 3.),
                        scale(
                            add(scale(hu, angle.cos()), scale(hv, angle.sin())),
                            (8_f64 / 9.).sqrt(),
                        ),
                    )
                } else {
                    radial
                };
                add(
                    parent_position,
                    scale(direction, if methyl { 1.09 } else { 1.08 }),
                )
            });
            for (i, position) in hydrogens.enumerate() {
                if let Some(id) = substituent.hydrogens.get(i) {
                    positions.insert(*id, position);
                } else if i < substituent.hydrogens.len() + substituent.folded {
                    folded.push(Hydrogen {
                        parent,
                        xyz: position.map(|x| x as f32),
                    });
                }
            }
        }
    }
    let bridge_hints: Vec<_> = cluster
        .bridges
        .iter()
        .filter_map(|id| Some(sub(hint(*id)?, middle_hint)))
        .collect();
    let hints: Vec<_> = bridge_hints.iter().copied().zip(0..).collect();
    let (u, v, score) = fit_circle(axis, &hints, cluster.bridges.len());
    let mut best = ([0, 1, 2, 3], u, v, score);
    // Two or three sites have one assignment up to rotation and reflection,
    // both handled by fit_circle. For four, only the opposite partner of
    // the first H matters: these three representatives cover every pairing.
    if cluster.bridges.len() == 4 {
        for assignment in [[0, 2, 1, 3], [0, 1, 3, 2]] {
            let hints: Vec<_> = bridge_hints.iter().copied().zip(assignment).collect();
            let (u, v, score) = fit_circle(axis, &hints, 4);
            if score > best.3 {
                best = (assignment, u, v, score);
            }
        }
    }
    let (assignment, u, v, _) = best;
    let hydride_radius = (1.76_f64.powi(2) - metal_half.powi(2)).sqrt();
    for (id, site) in cluster.bridges.iter().zip(assignment) {
        let angle = TAU * site as f64 / cluster.bridges.len() as f64;
        positions.insert(
            *id,
            scale(
                add(scale(u, angle.cos()), scale(v, angle.sin())),
                hydride_radius,
            ),
        );
    }
    let atoms = source
        .atoms
        .iter()
        .filter(|a| selected.contains(&a.id) && a.attachment.is_none())
        .map(|a| {
            let xyz = positions
                .get(&a.id)
                .ok_or(Error::Coordinates("Missing cluster atom"))?;
            Ok(Placed {
                id: a.id,
                xyz: xyz.map(|x| x as f32),
            })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let mut model = Model3d::new(source, atoms, folded, ForceField::Uff);
    // Keep the persistent source order that Model3d::new fingerprinted:
    // physical atoms first, then drawing-only anchors. Live linked_ids still
    // returns document order, including explicitly drawn ligand H atoms.
    model.linked_atoms = model.chemistry_ids(source);
    model.seed = super::DEFAULT_SEED;
    model.coordination_guess = true;
    model.rotation = [1., 0., 0., 0.];
    model
        .notes
        .push("Approximate η5 Cp/Cp* diruthenium hydride starting geometry".into());
    Ok(Some(model))
}

fn recognize(doc: &Document, selected: &HashSet<u64>) -> Option<Cluster> {
    if doc.generic.links.iter().any(|l| selected.contains(&l.atom))
        || doc
            .generic
            .repeats
            .iter()
            .any(|r| r.members.iter().any(|id| selected.contains(id)))
        || doc.atoms.iter().any(|a| {
            (!a.centroid.is_empty()
                && a.attachment != Some(Kind::MultiCenter)
                && a.centroid.iter().any(|id| selected.contains(id)))
                || selected.contains(&a.id)
                    && (a.stereo.is_some()
                        || a.stereo_group.is_some()
                        || a.radical_electrons != 0
                        || a.display.variable.is_some())
        })
    {
        return None;
    }
    let topology = crate::models3d::coordination_topology(doc, selected.clone())?;
    if topology.metals.iter().any(|id| {
        doc.atom(*id)
            .is_none_or(|a| a.element != "Ru" || a.explicit_h != 0)
    }) || topology.terminals.iter().any(|h| !h.is_empty())
        || !(2..=4).contains(&topology.bridges.len())
        || doc.bonds.iter().any(|b| {
            topology.metals.contains(&b.a)
                && topology.metals.contains(&b.b)
                && !matches!(b.order, 1..=3)
        })
        || doc.atoms.iter().any(|a| {
            selected.contains(&a.id)
                && a.element == "H"
                && (a.explicit_h != 0 || !matches!(a.charge, -1 | 0))
        })
    {
        return None;
    }
    let mut ligands = Vec::new();
    for face in topology.ligands {
        if doc.atom(face.anchor)?.charge != 0 {
            return None;
        }
        let mut substituents = Vec::new();
        for &carbon in &face.ring {
            let methyl = face.methyls.iter().copied().find(|id| {
                doc.bonds
                    .iter()
                    .any(|b| (b.a == carbon && b.b == *id) || (b.b == carbon && b.a == *id))
            });
            if methyl.is_some() && doc.atom(carbon)?.explicit_h != 0 {
                return None;
            }
            let parent = methyl.unwrap_or(carbon);
            let hydrogens: Vec<_> = face
                .hydrogens
                .iter()
                .filter_map(|&(id, p)| (p == parent).then_some(id))
                .collect();
            let atom = doc.atom(parent)?;
            if hydrogens
                .iter()
                .any(|id| doc.atom(*id).is_none_or(|a| a.charge != 0))
                || methyl.is_some() && atom.charge != 0
            {
                return None;
            }
            let expected: usize = if methyl.is_some() { 3 } else { 1 };
            let folded = if atom.explicit_h == 0 && !atom.no_implicit {
                expected.checked_sub(hydrogens.len())?
            } else {
                usize::try_from(atom.explicit_h).ok()?
            };
            if hydrogens.len() + folded != expected {
                return None;
            }
            substituents.push(Substituent {
                carbon,
                methyl,
                hydrogens,
                folded,
            });
        }
        ligands.push(Ligand {
            anchor: face.anchor,
            ring: face.ring,
            substituents,
        });
    }
    Some(Cluster {
        metals: topology.metals,
        ligands: ligands.try_into().ok()?,
        bridges: topology.bridges,
    })
}

fn add(a: V, b: V) -> V {
    let [x, y, z] = a;
    let [u, v, w] = b;
    [x + u, y + v, z + w]
}
fn sub(a: V, b: V) -> V {
    add(a, scale(b, -1.))
}
fn scale(a: V, k: f64) -> V {
    a.map(|v| v * k)
}
fn dot(a: V, b: V) -> f64 {
    let [x, y, z] = a;
    let [u, v, w] = b;
    x * u + y * v + z * w
}
fn cross(a: V, b: V) -> V {
    let [x, y, z] = a;
    let [u, v, w] = b;
    [y * w - z * v, z * u - x * w, x * v - y * u]
}
fn unit(a: V) -> Option<V> {
    let n = dot(a, a).sqrt();
    (n > 1e-8).then(|| scale(a, 1. / n))
}

/// Orthogonal circle fit around a fixed axis, including both cycle windings.
/// Its phase uses all available XYZ hints; a flat view has a deterministic
/// depth choice. The score is used to compare hydride site assignments.
fn fit_circle(axis: V, hints: &[(V, usize)], count: usize) -> (V, V, f64) {
    let reference = if dot(axis, [0., 0., 1.]).abs() < 0.9 {
        [0., 0., 1.]
    } else {
        [0., 1., 0.]
    };
    let u = unit(cross(axis, reference)).unwrap_or([0., 1., 0.]);
    let v = cross(axis, u);
    let (mut a, mut b) = ([0.; 3], [0.; 3]);
    for &(hint, i) in hints {
        let angle = TAU * i as f64 / count as f64;
        a = add(a, scale(hint, angle.cos()));
        b = add(b, scale(hint, angle.sin()));
    }
    let mut best = (u, v, -1.);
    for sign in [1., -1.] {
        let c = dot(a, u) + sign * dot(b, v);
        let s = dot(a, v) - sign * dot(b, u);
        let phase = s.atan2(c);
        let score = c.hypot(s);
        if score > best.2 {
            best = (
                add(scale(u, phase.cos()), scale(v, phase.sin())),
                scale(add(scale(u, -phase.sin()), scale(v, phase.cos())), sign),
                score,
            );
        }
    }
    best
}

#[cfg(test)]
mod tests;
