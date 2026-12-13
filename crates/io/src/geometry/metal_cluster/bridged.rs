//! Shared bridges must be placed relative to *both* metal centres. Growing
//! the two coordination shells independently can place Cp substituents in
//! the core, creating spurious metal contacts before the first relaxation.
use super::*;

struct Bridge {
    id: u64,
    methyl: Option<u64>,
    methine: bool,
    distance: f64,
}

struct Core {
    metals: [u64; 2],
    ligands: [Ligand; 2],
    bridges: Vec<Bridge>,
    terminals: [Vec<u64>; 2],
}

fn recognize(doc: &Document, selected: &HashSet<u64>) -> Option<Core> {
    let mut metals = Vec::new();
    for a in doc.atoms.iter().filter(|a| selected.contains(&a.id)) {
        if a.element == "Ru" && a.explicit_h == 0 {
            metals.push(a.id);
        }
    }
    let mut metals: [u64; 2] = metals.try_into().ok()?;
    let mut adjacent = HashMap::<u64, Vec<u64>>::new();
    for b in doc.bonds.iter().filter(|b| selected.contains(&b.a)) {
        if b.stereo.is_some()
            || crate::bonds::is_stereo_marker(&b.display)
            || (metals.contains(&b.a) && metals.contains(&b.b) && !matches!(b.order, 1..=3))
        {
            return None;
        }
        adjacent.entry(b.a).or_default().push(b.b);
        adjacent.entry(b.b).or_default().push(b.a);
    }
    metals.sort_unstable();
    let mut faces = selected.clone();
    let mut terminals: [Vec<u64>; 2] = Default::default();
    let mut bridges = Vec::new();
    let mut elements = Vec::new();
    for a in doc
        .atoms
        .iter()
        .filter(|a| selected.contains(&a.id) && a.attachment.is_none())
    {
        let neighbors = adjacent.get(&a.id)?;
        if let &[metal] = neighbors.as_slice()
            && a.element == "Cl"
            && a.explicit_h == 0
            && matches!(a.charge, -1 | 0)
        {
            let side = metals.iter().position(|&m| m == metal)?;
            terminals.get_mut(side)?.push(a.id);
            faces.remove(&a.id);
            continue;
        }
        if !metals.iter().all(|m| neighbors.contains(m)) {
            continue;
        }
        let mut others = neighbors.iter().copied().filter(|id| !metals.contains(id));
        let methyl = others.next();
        if others.next().is_some() || !faces.remove(&a.id) {
            return None;
        }
        let distance = match (a.element.as_str(), methyl, a.explicit_h) {
            ("O", None, 0) if matches!(a.charge, -2 | 0) => 1.85,
            ("Cl", None, 0) if matches!(a.charge, -1 | 0) => 2.45,
            ("H", None, 0) if matches!(a.charge, -1 | 0) => 1.76,
            ("C", Some(id), 0 | 1) if a.charge == 0 && (a.no_implicit || a.explicit_h == 1) => {
                let m = doc.atom(id)?;
                if m.element != "C"
                    || m.charge != 0
                    || m.attachment.is_some()
                    || !(m.explicit_h == 3 || m.explicit_h == 0 && !m.no_implicit)
                    || adjacent.get(&id)?.as_slice() != [a.id]
                    || !faces.remove(&id)
                {
                    return None;
                }
                if a.explicit_h == 1 { 2.1 } else { 1.95 }
            }
            _ => return None,
        };
        elements.push(a.element.as_str());
        bridges.push(Bridge {
            id: a.id,
            methyl,
            methine: a.explicit_h == 1,
            distance,
        });
    }
    elements.sort_unstable();
    if !matches!(
        (elements.as_slice(), terminals.each_ref().map(Vec::len)),
        (
            ["Cl", "Cl"] | ["Cl", "Cl", "Cl"] | ["C", "C"] | ["C", "C", "H"],
            [0, 0]
        ) | (["Cl", "Cl"], [1, 1])
            | (["O"], [1, 1] | [2, 2])
    ) {
        return None;
    }
    // The shared face recognizer validates the complete remaining graph.
    let mut skeleton = Document {
        atoms: doc
            .atoms
            .iter()
            .filter(|a| faces.contains(&a.id))
            .cloned()
            .collect(),
        ..Default::default()
    };
    for b in doc.bonds.iter().filter(|b| selected.contains(&b.a)) {
        if faces.contains(&b.a) && faces.contains(&b.b) {
            skeleton.bonds.push(b.clone());
        } else if b.order != 1 {
            return None;
        }
    }
    let topology = crate::models3d::coordination_faces(&skeleton, faces)?;
    Some(Core {
        metals: topology.metals,
        ligands: ligands(doc, topology.ligands)?,
        bridges,
        terminals,
    })
}

pub(super) fn start(doc: &Document, selected: &HashSet<u64>) -> Result<Option<Model3d>, Error> {
    let Some(Core {
        metals: [left, right],
        ligands,
        bridges,
        terminals,
    }) = recognize(doc, selected)
    else {
        return Ok(None);
    };
    let hint = |id| {
        doc.atom(id).map(|a| {
            [
                a.position.x as f64,
                -f64::from(a.position.y),
                a.depth as f64,
            ]
        })
    };
    let l = hint(left).ok_or(Error::Coordinates("Missing cluster metal"))?;
    let r = hint(right).ok_or(Error::Coordinates("Missing cluster metal"))?;
    let axis = unit(sub(r, l)).unwrap_or([1., 0., 0.]);
    let mid = scale(add(l, r), 0.5);
    // Generic contact estimates in Å. The face separation and bridge radius
    // are only an initial guess; neither is constrained in the optimizer.
    let half = if bridges.len() == 1 {
        // A single oxo bridge can be nearly linear. Leave more angular
        // freedom on the two-legged half sandwich.
        if terminals[0].len() == 2 { 1.85 } else { 1.75 }
    } else if !terminals[0].is_empty() {
        1.8
    } else if bridges.iter().any(|b| b.methyl.is_some()) {
        1.3
    } else if bridges.len() == 3 {
        1.5
    } else {
        1.65
    };
    let mut positions = HashMap::from([(left, scale(axis, -half)), (right, scale(axis, half))]);
    let mut folded = Vec::new();
    let hints: Vec<_> = bridges
        .iter()
        .enumerate()
        .filter_map(|(i, b)| Some((sub(hint(b.id)?, mid), i)))
        .collect();
    let (u, v, _) = fit_circle(axis, &hints, bridges.len());
    for (i, b) in bridges.iter().enumerate() {
        let angle = TAU * i as f64 / bridges.len() as f64;
        let radial = add(scale(u, angle.cos()), scale(v, angle.sin()));
        let tangent = cross(axis, radial);
        let site = scale(radial, (b.distance.powi(2) - half * half).sqrt());
        positions.insert(b.id, site);
        let Some(id) = b.methyl else { continue };
        let direction = if b.methine {
            let outward = scale(radial, 1. / 3_f64.sqrt());
            let side = scale(tangent, (2_f64 / 3.).sqrt());
            folded.push(Hydrogen {
                parent: b.id,
                xyz: add(site, scale(sub(outward, side), 1.09)).map(|x| x as f32),
            });
            add(outward, side)
        } else {
            radial
        };
        let methyl = add(site, scale(direction, 1.5));
        positions.insert(id, methyl);
        let normal = cross(axis, direction);
        for j in 0..3 {
            let phase = TAU * j as f64 / 3.;
            let side = add(scale(normal, phase.cos()), scale(axis, phase.sin()));
            let ch = add(scale(direction, 1. / 3.), scale(side, (8_f64 / 9.).sqrt()));
            folded.push(Hydrogen {
                parent: id,
                xyz: add(methyl, scale(ch, 1.09)).map(|x| x as f32),
            });
        }
    }
    let ligand_hint = ligand_hints(doc, selected, hint);
    for ((face, sign), chlorides) in ligands.iter().zip([-1., 1.]).zip(terminals) {
        let outward = scale(axis, sign);
        let metal = scale(outward, half);
        // For unspecified stereochemistry put terminal ligands on opposite
        // sides of the bridge plane. Point each Cp away from its stool legs.
        let mut cap = outward;
        for (i, id) in chlorides.iter().enumerate() {
            let spread = if chlorides.len() == 2 {
                if i == 0 { 0.8 } else { -0.8 }
            } else {
                0.
            };
            let side = add(scale(v, sign), scale(u, spread));
            let direction = unit(add(side, scale(outward, 0.12))).unwrap_or(outward);
            positions.insert(*id, add(metal, scale(direction, 2.38)));
            cap = sub(cap, scale(direction, 0.82));
        }
        if bridges.len() == 1 {
            cap = sub(
                cap,
                scale(u, (1.85_f64.powi(2) - half * half).sqrt() / 1.85),
            );
        }
        let normal = unit(cap).unwrap_or(outward);
        let mut heavy = HashMap::new();
        let mut hydrogens = Vec::new();
        place_ligand(
            face,
            add(metal, scale(normal, 1.80)),
            scale(normal, sign),
            ligand_hint,
            &mut heavy,
            &mut hydrogens,
        );
        // With projecting alkyl bridges, scan rotation about the metal axis.
        // Score *inter*-fragment contacts only. Use the same transformation
        // for the ring and all its hydrogens, including folded ones.
        if !chlorides.is_empty() || bridges.iter().any(|b| b.methyl.is_some()) {
            let contacts = |xyz: &HashMap<u64, V>, hs: &[Hydrogen]| {
                let mut points = xyz
                    .iter()
                    .map(|(&id, &p)| {
                        let radius = if doc.atom(id).is_some_and(|a| a.element == "H") {
                            1.1
                        } else {
                            1.7
                        };
                        (p, radius)
                    })
                    .collect::<Vec<_>>();
                points.extend(hs.iter().map(|h| (h.xyz.map(f64::from), 1.1)));
                points
            };
            let core = contacts(&positions, &folded);
            let ring = contacts(&heavy, &hydrogens);
            let rotate = |p, angle: f64| {
                let p = sub(p, metal);
                let along = scale(normal, dot(normal, p));
                add(
                    add(along, metal),
                    add(
                        scale(sub(p, along), angle.cos()),
                        scale(cross(normal, p), angle.sin()),
                    ),
                )
            };
            let mut best = (f64::INFINITY, 0.);
            for i in 0..72 {
                let angle = TAU * i as f64 / 72.;
                let mut penalty = 0.;
                for &(p, r) in &ring {
                    let p = rotate(p, angle);
                    for &(q, s) in &core {
                        let d = sub(p, q);
                        penalty += (1. - dot(d, d) / ((r + s) * (r + s))).max(0.).powi(4);
                    }
                }
                if penalty + 1e-10 < best.0 {
                    best = (penalty, angle);
                }
            }
            for p in heavy.values_mut() {
                *p = rotate(*p, best.1);
            }
            for h in &mut hydrogens {
                h.xyz = rotate(h.xyz.map(f64::from), best.1).map(|x| x as f32);
            }
        }
        positions.extend(heavy);
        folded.extend(hydrogens);
    }
    finish(
        doc,
        selected,
        positions,
        folded,
        "Approximate bridged η5 cyclopentadienyl diruthenium starting geometry",
    )
}
