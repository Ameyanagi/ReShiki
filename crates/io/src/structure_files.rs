//! Single-structure chemical files for Save As. Independent models have
//! independent origins, so only use a conformer that covers the whole drawing.

use crate::{
    chemistry::{document, electronic::Hybridization, molfile},
    document::{Document, Point},
    editing::{covalent_radius, open_angle},
    qc_input::{SdfEntry, write_sdf},
    qcdata::Frame,
    science,
};
use std::{collections::HashMap, fmt::Write};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
struct Site<'a> {
    symbol: &'a str,
    number: u8,
    charge: i32,
    isotope: u16,
    aromatic: bool,
    hybridization: Hybridization,
    xyz: [f64; 3],
}

const HYDROGEN: Site<'static> = Site {
    symbol: "H",
    number: 1,
    charge: 0,
    isotope: 0,
    aromatic: false,
    hybridization: Hybridization::S,
    xyz: [0.; 3],
};

type Bond = (usize, usize, u8);

/// Write one `mol2`, `pdb` or `sdf` record. A complete, current 3D model
/// supplies its own coordinates and hydrogens, independent of view settings.
/// Without one, export all drawing atoms together in MOL's Y-up coordinates.
/// Planar MOL2 expands undrawn hydrogens. SDF also uses the drawing when
/// explicitly unknown stereo or other annotations require the MOL writer.
pub fn write(doc: &Document, format: &str) -> Result<Vec<u8>, String> {
    if !matches!(format, "mol2" | "pdb" | "sdf") {
        return Err(format!("Unknown structure file format: {format}"));
    }
    if doc.has_smarts() {
        return Err("Save SMARTS queries as ReShiki to retain their search patterns.".into());
    }
    let first = doc.atoms.first().ok_or("The drawing has no atoms.")?;
    let model = match doc.models.as_slice() {
        [model] if model.atoms.len() == doc.atoms.len() && !model.is_stale(doc) => Some(model),
        _ => None,
    };
    // The drawing MOL writer also handles generic groups, attachments,
    // enhanced stereo and bond types beyond the 3D SDF writer's scope.
    // Coordinates alone can turn explicitly unknown stereo into a definite assignment.
    if format == "sdf"
        && (model.is_none()
            || !doc.generic.is_empty()
            || doc.atoms.iter().any(|a| {
                a.attachment.is_some()
                    || a.stereo_group.is_some()
                    || a.radical_electrons != 0
                    || a.map_num != 0
            })
            || doc.bonds.iter().any(|b| {
                !(1..=4).contains(&b.order)
                    || b.stereo.as_deref() == Some("any")
                    || (!b.projection && b.display == "wavy")
            }))
    {
        let mut text = molfile::write_document(doc).map_err(|error| error.to_string())?;
        text.push_str("$$$$\n");
        return Ok(text.into_bytes());
    }
    let molecule = document::prepare(doc).map_err(|error| error.to_string())?;
    let graph = &molecule.state.graph;
    let mut sites = Vec::with_capacity(doc.atoms.len());
    for (((atom, drawn), p), &hybridization) in graph
        .atoms
        .iter()
        .zip(&doc.atoms)
        .zip(&molecule.positions)
        .zip(&molecule.state.hybridizations)
    {
        if atom.atomic_number == 0 {
            return Err("Structure export needs an element for each atom.".into());
        }
        sites.push(Site {
            symbol: &drawn.element,
            number: atom.atomic_number,
            charge: i32::from(atom.charge),
            isotope: atom.isotope,
            aromatic: atom.aromatic,
            hybridization,
            xyz: [
                p.x,
                p.y,
                f64::from(drawn.depth) / document::WORLD_PER_DEPICT_UNIT,
            ],
        });
    }
    // PDB has no aromatic bond code. Use the same alternating bonds as MOL.
    let kekule;
    let edges = if format == "pdb" && graph.bonds.iter().any(|b| b.aromatic) {
        kekule = document::kekule(&molecule).map_err(|error| error.to_string())?;
        &kekule.assignment.graph.bonds
    } else {
        &graph.bonds
    };
    let mut bonds: Vec<Bond> = edges
        .iter()
        .map(|b| {
            (
                b.a,
                b.b,
                if format == "mol2" && b.aromatic {
                    4
                } else {
                    b.order
                },
            )
        })
        .collect();

    if let Some(model) = model {
        let sources = model.frame_sources();
        let indices: HashMap<_, _> = sources
            .iter()
            .enumerate()
            .filter_map(|(i, id)| Some(((*id)?, i)))
            .collect();
        let mut frame = vec![HYDROGEN; sources.len()];
        let frame_index = |i: usize| {
            molecule
                .ids
                .get(i)
                .and_then(|id| indices.get(id))
                .copied()
                .ok_or("The model does not match the drawing.")
        };
        for (i, site) in sites.iter().enumerate() {
            *frame.get_mut(frame_index(i)?).ok_or("Missing model atom")? = *site;
        }
        for (site, xyz) in frame.iter_mut().zip(model.frame_positions()) {
            site.xyz = xyz.map(f64::from);
        }
        sites = frame;
        for (a, b, _) in &mut bonds {
            *a = frame_index(*a)?;
            *b = frame_index(*b)?;
        }
        if !model.hydrogens.is_empty() {
            let all = science::frame_bonds(doc, &sources).map_err(|e| e.to_string())?;
            bonds.extend(all.into_iter().filter(|&(a, b, _)| {
                sources.get(a) == Some(&None) || sources.get(b) == Some(&None)
            }));
        }
    } else if format == "mol2" && doc.atoms.iter().all(|a| a.depth == 0.) {
        // MOL2 readers infer formal charges from *explicit* neighbors. Give
        // undrawn hydrogens planar positions without moving the drawn atoms.
        // Never add estimated positions to a measured 3D conformer.
        let mut neighbors = vec![Vec::new(); sites.len()];
        for &(a, b, _) in &bonds {
            for (from, to) in [(a, b), (b, a)] {
                let [x, y, _] = sites.get(to).ok_or("Unknown MOL2 atom")?.xyz;
                neighbors
                    .get_mut(from)
                    .ok_or("Unknown MOL2 atom")?
                    .push(Point::new(x as f32, y as f32));
            }
        }
        for (i, ((atom, valence), mut adjacent)) in graph
            .atoms
            .iter()
            .zip(&molecule.state.valences)
            .zip(neighbors)
            .enumerate()
        {
            let count = u32::from(atom.explicit_hydrogens) + valence.implicit_hydrogens;
            if count == 0 {
                continue;
            }
            let parent = sites.get(i).ok_or("Unknown MOL2 atom")?;
            let [x, y, _] = parent.xyz;
            let center = Point::new(x as f32, y as f32);
            let radius = covalent_radius(parent.symbol) + covalent_radius("H");
            let degree = adjacent.len();
            let base = f64::from(open_angle(center, &adjacent));
            for h in 0..count {
                let angle = match degree {
                    0 => std::f64::consts::TAU * f64::from(h) / f64::from(count),
                    1 => {
                        base + std::f64::consts::PI * (f64::from(2 * h + 1) - f64::from(count))
                            / f64::from(count + 1)
                    }
                    _ => f64::from(open_angle(center, &adjacent)),
                };
                let hx = x + radius * angle.cos();
                let hy = y + radius * angle.sin();
                adjacent.push(Point::new(hx as f32, hy as f32));
                bonds.push((i, sites.len(), 1));
                sites.push(Site {
                    xyz: [hx, hy, 0.],
                    ..HYDROGEN
                });
            }
        }
    }
    if bonds.iter().any(|&(_, _, order)| !(1..=4).contains(&order)) {
        return Err("Only single, double, triple and aromatic bonds can be exported here. Save as ReShiki to keep other bond types.".into());
    }
    let text = match format {
        "mol2" => mol2(&sites, &bonds)?,
        "pdb" => pdb(&sites, &bonds)?,
        _ => {
            let (charge, multiplicity) = science::model_state(doc, first.id);
            write_sdf(&[SdfEntry {
                title: "ReShiki",
                frame: &Frame {
                    numbers: sites.iter().map(|s| s.number).collect(),
                    positions_angstrom: sites.iter().map(|s| s.xyz).collect(),
                    isotopes: sites.iter().map(|s| s.isotope).collect(),
                    masses_amu: vec![],
                    drawing_atoms: vec![],
                    charge,
                    multiplicity,
                },
                bonds: &bonds,
                formal_charges: &sites.iter().map(|s| s.charge).collect::<Vec<_>>(),
                properties: &[],
            }])
            .map_err(|error| error.to_string())?
        }
    };
    Ok(text.into_bytes())
}

fn mol2(sites: &[Site], bonds: &[Bond]) -> Result<String, String> {
    use Hybridization::{Sp, Sp2, Sp3};
    let mut text = format!(
        "@<TRIPOS>MOLECULE\nReShiki\n{} {} 1 0 0\nSMALL\nUSER_CHARGES\n\n@<TRIPOS>ATOM\n",
        sites.len(),
        bonds.len()
    );
    let mut neighbors = vec![Vec::new(); sites.len()];
    for &(a, b, order) in bonds {
        for (i, j) in [(a, b), (b, a)] {
            neighbors
                .get_mut(i)
                .ok_or("Unknown MOL2 atom")?
                .push((sites.get(j).ok_or("Unknown MOL2 atom")?.symbol, order));
        }
    }
    let carbonyl = |i: usize| neighbors.get(i).is_some_and(|n| n.contains(&("O", 2)));
    let mut amide = std::collections::HashSet::new();
    let mut amide_nitrogen = std::collections::HashSet::new();
    for &(a, b, order) in bonds {
        if order == 1 {
            for (c, n) in [(a, b), (b, a)] {
                if sites.get(c).is_some_and(|s| s.symbol == "C")
                    && carbonyl(c)
                    && sites.get(n).is_some_and(|s| s.symbol == "N" && !s.aromatic)
                {
                    amide.insert((c, n));
                    amide_nitrogen.insert(n);
                }
            }
        }
    }
    for (i, (site, adjacent)) in sites.iter().zip(&neighbors).enumerate() {
        let id = i + 1;
        let Site {
            symbol,
            xyz: [x, y, z],
            charge,
            aromatic,
            hybridization,
            ..
        } = *site;
        // Common SYBYL types. The charge column carries formal charges,
        // without implying that a partial-charge calculation was performed.
        let kind = match symbol {
            "C" if aromatic => "C.ar",
            "C" if hybridization == Sp => "C.1",
            "C" if hybridization == Sp2 => "C.2",
            "C" => "C.3",
            // Pyrrole-like nitrogens contribute their lone pair to the ring.
            // N.ar here would turn a neutral three-coordinate N into N+.
            "N" if aromatic && charge == 0 && adjacent.len() == 3 => "N.pl3",
            "N" if aromatic => "N.ar",
            "N" if charge > 0 && hybridization == Sp3 => "N.4",
            "N" if amide_nitrogen.contains(&i) => "N.am",
            "N" if hybridization == Sp => "N.1",
            "N" if hybridization == Sp2 && adjacent.iter().any(|&(_, o)| o == 2) => "N.2",
            "N" if hybridization == Sp2 => "N.pl3",
            "N" => "N.3",
            "O" if adjacent.iter().any(|&(_, o)| o == 2) => "O.2",
            "O" => "O.3",
            "P" => "P.3",
            "S" => match adjacent.iter().filter(|&&bond| bond == ("O", 2)).count() {
                2 => "S.o2",
                1 => "S.o",
                _ if hybridization == Sp2 => "S.2",
                _ => "S.3",
            },
            other => other,
        };
        let _ = writeln!(
            text,
            "{id} {symbol}{id} {x:.6} {y:.6} {z:.6} {kind} 1 MOL {charge}.0000"
        );
    }
    text.push_str("@<TRIPOS>BOND\n");
    for (i, &(a, b, order)) in bonds.iter().enumerate() {
        let kind = match order {
            4 => "ar",
            3 => "3",
            2 => "2",
            _ if amide.contains(&(a, b)) || amide.contains(&(b, a)) => "am",
            _ => "1",
        };
        let _ = writeln!(text, "{} {} {} {kind}", i + 1, a + 1, b + 1);
    }
    text.push_str("@<TRIPOS>SUBSTRUCTURE\n1 MOL 1\n");
    Ok(text)
}

fn pdb(sites: &[Site], bonds: &[Bond]) -> Result<String, String> {
    if sites.len() > 99_999 {
        return Err("PDB atom serial numbers cannot exceed 99999.".into());
    }
    let mut text = String::new();
    for (i, site) in sites.iter().enumerate() {
        let serial = i + 1;
        let symbol = site.symbol.to_ascii_uppercase();
        // Leave two digits for atom names, starting a new residue as needed.
        let residue = i / 99 + 1;
        let name = format!("{symbol:>2}{}", i % 99 + 1);
        let charge = match site.charge {
            0 => String::new(),
            1..=9 => format!("{}+", site.charge),
            -9..=-1 => format!("{}-", -site.charge),
            _ => return Err("PDB requires a single-digit formal charge.".into()),
        };
        let [x, y, z] = site.xyz;
        let coords = format!("{x:8.3}{y:8.3}{z:8.3}");
        if coords.len() != 24 {
            return Err("An atom coordinate does not fit the PDB 8-column field.".into());
        }
        let _ = writeln!(
            text,
            "HETATM{serial:5} {name:<4} MOL A{residue:4}    {coords}  1.00  0.00          {symbol:>2}{charge:>2}"
        );
    }
    let mut connections = vec![Vec::new(); sites.len()];
    for &(a, b, order) in bonds {
        // PDB readers commonly interpret repeated targets as a bond order.
        for (from, to) in [(a, b), (b, a)] {
            connections
                .get_mut(from)
                .ok_or("Unknown PDB atom")?
                .extend(std::iter::repeat_n(to + 1, usize::from(order)));
        }
    }
    for (i, targets) in connections.iter_mut().enumerate() {
        targets.sort_unstable();
        for group in targets.chunks(4) {
            let _ = write!(text, "CONECT{:5}", i + 1);
            for target in group {
                let _ = write!(text, "{target:5}");
            }
            text.push('\n');
        }
    }
    text.push_str("END\n");
    Ok(text)
}
