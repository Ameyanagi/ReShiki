//! MOL writing adapted from RDKit MolFileWriter.cpp (2026.03.6).
//! Copyright (C) 2003-2023 Greg Landrum and other RDKit contributors.
//! BSD-3-Clause; see licenses/rdkit/LICENSE and NOTICE.
use super::{
    ELEMENTS, ISOTOPES, RDKIT_VERSION,
    document::{self, Molecule},
    graph::{Atom, Graph, Valence},
    kekulize::Direction,
    ranking::{Metadata, StereoGroup},
    stereo::{allene, perception::RingKind, wedging},
};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
mod generic;
mod import;
mod read;
#[cfg(test)]
mod superatom_tests;
mod superatoms;
#[cfg(test)]
mod tests;
pub use read::{FileAnnotations, Imported, ReadError, Superatom, read};
pub(crate) use read::{read_for_drawing, read_reaction};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Invalid MOL output: {0}")]
    Invalid(String),
    #[error(transparent)]
    Preparation(#[from] document::Error),
    #[error("MOL stereochemistry: {0}")]
    Stereo(String),
    #[error("MOL cannot preserve hydrogen, partial or quadruple bonds; use native or CDXML")]
    UnsupportedBond,
    #[error(transparent)]
    Depiction(#[from] super::depict::Error),
    #[error("Could not format MOL output: {0}")]
    Formatting(#[from] std::fmt::Error),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Options {
    pub force_v3000: bool,
}

pub(crate) const STEREO_FALLBACK_NOTICE: &str =
    "Exported as 2D because the 3D coordinates no longer match the drawn stereochemistry";

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
fn at<T>(items: &[T], index: usize) -> Result<&T, Error> {
    items
        .get(index)
        .ok_or_else(|| invalid("Missing MOL graph item"))
}

/// Write a prepared 2D molecule using the default publication interchange
/// conventions. V3000 is automatic for enhanced stereo groups, dative bonds,
/// and large graphs/coordinates. Queries and unsupported atom stereo are not
/// drawing data.
pub fn write(molecule: &Molecule, options: Options) -> Result<String, Error> {
    write_part(molecule, options, false, &[], &[], false, false)
}

/// Ungrouped drawing stereocenters describe a specific configuration. Mark them
/// absolute while retaining enhanced stereo groups for relative configurations.
/// Keep `write` unchanged for RDKit-compatible reference output.
pub fn write_absolute(molecule: &Molecule, options: Options) -> Result<String, Error> {
    write_part(molecule, options, false, &[], &[], true, false)
}

/// Molecular interchange needs a stereochemically valid 2D conformer even when
/// the editable drawing is an edge-on projection. Replace only a detached copy
/// of the coordinates; the drawing and its chemical annotations stay intact.
pub fn write_projected_absolute(molecule: &Molecule, options: Options) -> Result<String, Error> {
    write_absolute(&interchange_depiction(molecule)?, options)
}

/// Keep meaningful drawing depth when the exported coordinates describe the
/// prepared stereochemistry. The flag reports a fallback to the 2D depiction.
pub(crate) fn write_drawing_absolute(
    molecule: &Molecule,
    doc: &crate::document::Document,
    options: Options,
) -> Result<(String, bool), Error> {
    let (output, fallback) = write_drawing_part(molecule, doc, options, false, &[], true)?;
    Ok((superatoms::restore_output(output, doc, molecule)?, fallback))
}

fn write_drawing_part(
    molecule: &Molecule,
    doc: &crate::document::Document,
    options: Options,
    reaction: bool,
    attachments: &[crate::attachments::Attachment],
    absolute: bool,
) -> Result<(String, bool), Error> {
    let singlet_ids: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|atom| atom.singlet)
        .map(|atom| atom.id)
        .collect();
    let singlets: Vec<_> = molecule
        .ids
        .iter()
        .map(|id| singlet_ids.contains(id))
        .collect();
    let depths: HashMap<_, _> = doc.atoms.iter().map(|atom| (atom.id, atom.depth)).collect();
    let haworth_atoms = crate::haworth::interchange::recognized_atoms(doc);
    // Haworth depth is drawing perspective. If any exported atom belongs to
    // that convention, keep the existing 2D depiction without a fallback notice.
    let meaningful = !molecule.ids.iter().any(|id| haworth_atoms.contains(id))
        && molecule.ids.iter().any(|id| {
            depths.get(id).is_some_and(|depth| {
                f64::from(*depth).abs() / document::WORLD_PER_DEPICT_UNIT > 1e-3
            })
        });
    if meaningful {
        // Guard the serialized coordinates too: V2000 rounds to four decimal
        // places, and consumers perceive stereo from that rounded conformer.
        let attempt = || -> Result<String, Error> {
            let mut spatial = molecule.clone();
            for (position, id) in spatial.positions.iter_mut().zip(&spatial.ids) {
                position.z = f64::from(
                    *depths
                        .get(id)
                        .ok_or_else(|| invalid("Missing MOL drawing atom"))?,
                ) / document::WORLD_PER_DEPICT_UNIT;
            }
            spatial.state.conformer = Some(wedging::Conformer {
                positions: spatial.positions.clone(),
                is_3d: true,
            });
            let output = write_part(
                &spatial,
                options,
                reaction,
                attachments,
                &singlets,
                absolute,
                true,
            )?;
            let block = if reaction {
                // RXN CTABs have no 3D header hint. Let the written Z values
                // select perception, including rounding at the depth threshold.
                let mut block = String::from("\n     RDKit          2D\n\n");
                block.push_str("  0  0  0  0  0  0  0  0  0  0999 V3000\n");
                block.push_str(&output);
                block.push_str("M  END\n");
                block
            } else {
                output.clone()
            };
            let imported = read(&block).map_err(|error| invalid(error.to_string()))?;
            let canonical = |molecule: &Molecule| {
                super::smiles::write::write(&molecule.state, Default::default())
                    .map(|output| output.text)
                    .map_err(|error| Error::Stereo(error.to_string()))
            };
            // Only stereo perceived from the coordinates proves them. When the
            // written Z values round into the planar tolerance, the reader
            // falls back to the wedges, which say nothing about the depth.
            if !imported.annotations.is_3d || canonical(&imported.molecule)? != canonical(molecule)?
            {
                return Err(Error::Stereo(STEREO_FALLBACK_NOTICE.into()));
            }
            Ok(output)
        };
        if let Ok(output) = attempt() {
            return Ok((output, false));
        }
    }
    let detached;
    // Authoritative absence prevents identifiers from inferring stereo from
    // XY, but a plain 2D drawing can keep those coordinates in a MOL file:
    // the writer marks an unspecified stereogenic double bond as crossed.
    let molecule = if doc
        .bonds
        .iter()
        .any(|bond| bond.projection || bond.stereo_authoritative && bond.stereo.is_some())
        || doc.atoms.iter().any(|atom| atom.depth != 0.)
    {
        detached = interchange_depiction(molecule)?;
        &detached
    } else {
        molecule
    };
    Ok((
        write_part(
            molecule,
            options,
            reaction,
            attachments,
            &singlets,
            absolute,
            false,
        )?,
        meaningful,
    ))
}

pub(crate) fn has_projected_coordinates(doc: &crate::document::Document) -> bool {
    doc.bonds
        .iter()
        .any(|bond| bond.projection || bond.stereo_authoritative)
        || doc.atoms.iter().any(|atom| atom.depth != 0.)
}

fn interchange_depiction(molecule: &Molecule) -> Result<Molecule, Error> {
    document::validate_molecule(molecule)?;
    if molecule.positions.iter().any(|position| {
        [position.x, position.y, position.z]
            .iter()
            .any(|value| !value.is_finite() || value.abs() > 1e100)
    }) {
        return Err(invalid("Molecule dimensions or annotations changed"));
    }
    if molecule
        .state
        .graph
        .bonds
        .iter()
        .any(|bond| matches!(bond.order, 0 | 6 | 7))
    {
        return Err(Error::UnsupportedBond);
    }
    let ranks = molecule
        .state
        .properties
        .atoms
        .iter()
        .map(|atom| atom.cip_rank)
        .collect::<Vec<_>>();
    let conformer = super::depict::compute(&molecule.state, &ranks, None, Default::default())?;
    let mut detached = molecule.clone();
    detached.set_conformer(conformer);
    Ok(detached)
}

/// Write semantic ALL/ANY endpoints as V3000 properties. Distributed charges
/// and unbonded attachment points require CDXML/native storage instead.
pub fn write_document(doc: &crate::document::Document) -> Result<String, Error> {
    write_document_with_fallback(doc).map(|(output, _)| output)
}

pub(crate) fn write_document_with_fallback(
    doc: &crate::document::Document,
) -> Result<(String, bool), Error> {
    let mut proxy = crate::attachments::interchange_graph(doc).map_err(invalid)?;
    let mut endpoints = Vec::new();
    for a in doc.atoms.iter().filter(|a| a.attachment.is_some()) {
        let kind = a
            .attachment
            .ok_or_else(|| invalid("Missing attachment kind"))?;
        if a.charge != 0 || a.radical_electrons != 0 {
            return Err(invalid(
                "Distributed attachment charges/radicals require CDXML or native ReShiki",
            ));
        }
        let bonds: Vec<_> = proxy
            .bonds
            .iter_mut()
            .filter(|b| b.a == a.id || b.b == a.id)
            .collect();
        let [bond] = bonds.as_slice() else {
            return Err(invalid(
                "V3000 requires exactly one bond per attachment point; use CDXML",
            ));
        };
        if !matches!(bond.order, 1 | 5)
            || bond.stereo.is_some()
            || !matches!(bond.display.as_str(), "plain" | "dashed" | "dotted")
        {
            return Err(invalid("Unsupported V3000 attachment bond; use CDXML"));
        }
        for bond in bonds {
            if kind == crate::attachments::Kind::MultiCenter {
                if bond.b == a.id {
                    std::mem::swap(&mut bond.a, &mut bond.b);
                }
                bond.order = 5; // RDKit haptic convention: dummy donor → metal.
            }
        }
        endpoints.push(crate::attachments::Attachment {
            id: a.id,
            kind,
            members: a.centroid.clone(),
        });
    }
    let molecule = document::prepare(&proxy)?;
    let (output, fallback) = write_drawing_part(
        &molecule,
        doc,
        Options {
            force_v3000: !endpoints.is_empty() || !doc.generic.is_empty(),
        },
        false,
        &endpoints,
        true,
    )?;
    let output = generic::restore_output(output, doc)?;
    Ok((
        superatoms::restore_output(output, doc, &molecule)?,
        fallback,
    ))
}

/// Reaction CTABs retain aromatic bond types instead of assigning Kekulé bonds.
pub(crate) fn reaction_ctab_drawing(
    molecule: &Molecule,
    doc: &crate::document::Document,
) -> Result<(String, bool), Error> {
    write_drawing_part(
        molecule,
        doc,
        Options { force_v3000: true },
        true,
        &[],
        !molecule.state.metadata.groups.is_empty()
            || doc.atoms.iter().any(|atom| atom.stereo_group.is_some()),
    )
}

fn write_part(
    molecule: &Molecule,
    options: Options,
    reaction: bool,
    attachments: &[crate::attachments::Attachment],
    singlets: &[bool],
    absolute: bool,
    is_3d: bool,
) -> Result<String, Error> {
    let source = &molecule.state;
    source.graph.validate().map_err(invalid)?;
    source.metadata.validate(&source.graph).map_err(invalid)?;
    if source
        .metadata
        .atoms
        .iter()
        .any(|a| matches!(a.chiral_tag, 6..=8))
    {
        return Err(invalid(
            "MOL and RXN export cannot retain coordination configurations. Use stereochemical SMILES or native ReShiki.",
        ));
    }
    let (n, e) = (source.graph.atoms.len(), source.graph.bonds.len());
    let mut indices = HashMap::new();
    if molecule.rdkit_version != RDKIT_VERSION
        || molecule.ids.len() != n
        || if attachments.is_empty() {
            molecule.ids.iter().collect::<HashSet<_>>().len() != n
        } else {
            indices.extend(molecule.ids.iter().enumerate().map(|(i, &id)| (id, i)));
            indices.len() != n
        }
        || molecule.positions.len() != n
        || molecule.positions.iter().any(|p| {
            [p.x, p.y, p.z]
                .iter()
                .any(|v| !v.is_finite() || v.abs() > 1e100)
        })
        || source.properties.atoms.len() != n
        || source.valences.len() != n
        || source.directions.len() != e
        || source.properties.bond_codes.len() != e
        || source.hybridizations.len() != n
        || source.conjugated.len() != e
        || source.rings.kind != RingKind::Symmetric
        || source.metadata.atoms.iter().enumerate().any(|(center, a)| {
            !allene::supported(&source.graph, center, a.chiral_tag, a.chiral_permutation)
        })
        || source.metadata.bonds.iter().any(|b| b.stereo > 7)
    {
        return Err(invalid("Molecule dimensions or annotations changed"));
    }
    if source
        .graph
        .bonds
        .iter()
        .any(|b| matches!(b.order, 0 | 6 | 7))
    {
        return Err(Error::UnsupportedBond);
    }
    let kekule = (!reaction)
        .then(|| document::kekule(molecule))
        .transpose()?;
    let (graph, valences, directions) = if let Some(kekule) = &kekule {
        (
            &kekule.assignment.graph,
            &kekule.cache,
            &kekule.assignment.directions,
        )
    } else {
        (&source.graph, &source.valences, &source.directions)
    };
    let mut bonds = wedging::file_bonds(
        &wedging::WedgeState {
            graph: graph.clone(),
            metadata: source.metadata.clone(),
            // Drawing perception uses Unknown for both wavy singles and
            // crossed doubles; MOL's chooser distinguishes those directions.
            directions: graph
                .bonds
                .iter()
                .zip(directions)
                .map(|(bond, &direction)| {
                    if bond.order == 2 && direction == Direction::Unknown {
                        Direction::EitherDouble
                    } else {
                        direction
                    }
                })
                .collect(),
            rings: source.rings.clone(),
        },
        &wedging::WedgeProperties {
            valences: valences.clone(),
            attachment_points: vec![false; n],
        },
        &wedging::Conformer {
            positions: molecule.positions.clone(),
            is_3d,
        },
        &source
            .properties
            .atoms
            .iter()
            .map(|a| a.cip_rank)
            .collect::<Vec<_>>(),
    )
    .map_err(Error::Stereo)?;
    for (bond, original) in bonds.iter_mut().zip(&source.graph.bonds) {
        if !reaction && original.aromatic && bond.code == 3 {
            bond.code = 0;
        }
    }
    let mut degrees = vec![0usize; n];
    for bond in &graph.bonds {
        for atom in [bond.a, bond.b] {
            *degrees
                .get_mut(atom)
                .ok_or_else(|| invalid("Missing MOL degree"))? += 1;
        }
    }
    let v3000 = options.force_v3000
        || n > 999
        || e > 999
        || !source.metadata.groups.is_empty()
        || graph.bonds.iter().any(|b| b.order == 5)
        || molecule.positions.iter().any(|p| {
            [p.x, p.y, p.z]
                .iter()
                .any(|&v| v >= 100000. || v <= -10000.)
        });
    let chiral = u8::from(
        absolute
            && !source.metadata.groups.iter().any(|group| group.kind != 0)
            && source
                .metadata
                .atoms
                .iter()
                .any(|a| matches!(a.chiral_tag, 1 | 2 | 5)),
    );
    let mut output = if reaction {
        String::new()
    } else if is_3d {
        String::from("\n     RDKit          3D\n\n")
    } else {
        String::from("\n     RDKit          2D\n\n")
    };
    if v3000 {
        if !reaction {
            output.push_str("  0  0  0  0  0  0  0  0  0  0999 V3000\n");
        }
        output.push_str("M  V30 BEGIN CTAB\n");
        writeln!(
            output,
            "M  V30 COUNTS {n} {e} 0 0 {chiral}\nM  V30 BEGIN ATOM"
        )?;
    } else {
        writeln!(output, "{n:3}{e:3}  0  0{chiral:3}  0  0  0  0  0999 V2000")?;
    }
    for (i, atom) in graph.atoms.iter().enumerate() {
        let p = at(&molecule.positions, i)?;
        let symbol = if atom.atomic_number == 0 {
            "R"
        } else {
            at(ELEMENTS, usize::from(atom.atomic_number))?.symbol
        };
        let map = at(&source.metadata.atoms, i)?.map_number;
        let valence = nondefault_valence(atom, at(valences, i)?, *at(&degrees, i)?)?;
        if v3000 {
            write!(
                output,
                "M  V30 {} {symbol} {:.6} {:.6} {:.6} {map}",
                i + 1,
                p.x,
                p.y,
                p.z
            )?;
            if atom.charge != 0 {
                write!(output, " CHG={}", atom.charge)?;
            }
            if atom.isotope != 0 {
                write!(output, " MASS={}", isotope_mass(atom))?;
            }
            if let Some(radical) = radical_code(
                atom,
                at(valences, i)?,
                *at(&degrees, i)?,
                singlets.get(i).copied().unwrap_or(false),
            ) {
                write!(output, " RAD={radical}")?;
            }
            if valence != 0 {
                write!(
                    output,
                    " VAL={}",
                    if valence == 15 { -1 } else { valence as i32 }
                )?;
            }
            output.push('\n');
        } else {
            writeln!(
                output,
                "{:10.4}{:10.4}{:10.4} {symbol:<3}{:2}{:3}{:3}{:3}{:3}{valence:3}  0{:3}{:3}{map:3}{:3}{:3}",
                p.x, p.y, p.z, 0, 0, 0, 0, 0, 0, 0, 0, 0
            )?;
        }
    }
    if v3000 {
        output.push_str("M  V30 END ATOM\n");
        if e != 0 {
            output.push_str("M  V30 BEGIN BOND\n");
        }
    }
    for (i, (bond, stereo)) in graph.bonds.iter().zip(bonds).enumerate() {
        let order = if bond.order == 5 { 9 } else { bond.order };
        let (a, b) = (stereo.a + 1, stereo.b + 1);
        if v3000 {
            if let Some(attachment) = attachments.iter().find(|n| {
                molecule.ids.get(bond.a) == Some(&n.id) || molecule.ids.get(bond.b) == Some(&n.id)
            }) {
                let mut line = format!(
                    "{} {order} {a} {b} ENDPTS=({}",
                    i + 1,
                    attachment.members.len()
                );
                for id in &attachment.members {
                    let index = indices
                        .get(id)
                        .ok_or_else(|| invalid("Missing MOL attachment target"))?;
                    write!(line, " {}", index + 1)?;
                }
                write!(
                    line,
                    ") ATTACH={}",
                    if attachment.kind == crate::attachments::Kind::MultiCenter {
                        "ALL"
                    } else {
                        "ANY"
                    }
                )?;
                // V3000 continuation records concatenate without adding spaces.
                for (index, chunk) in line.as_bytes().chunks(70).enumerate() {
                    let text = std::str::from_utf8(chunk)
                        .map_err(|_| invalid("Invalid attachment record"))?;
                    writeln!(
                        output,
                        "M  V30 {text}{}",
                        if (index + 1) * 70 < line.len() {
                            "-"
                        } else {
                            ""
                        }
                    )?;
                }
                continue;
            }
            write!(output, "M  V30 {} {order} {a} {b}", i + 1)?;
            if stereo.code != 0 {
                let cfg = match stereo.code {
                    1 => 1,
                    3 | 4 => 2,
                    6 => 3,
                    _ => return Err(invalid("Unknown MOL bond stereo")),
                };
                write!(output, " CFG={cfg}")?;
            }
            output.push('\n');
        } else {
            writeln!(output, "{a:3}{b:3}{order:3} {:2}", stereo.code)?;
        }
    }
    if v3000 {
        if e != 0 {
            output.push_str("M  V30 END BOND\n");
        }
        if !source.metadata.groups.is_empty() || reaction && absolute {
            collections(&mut output, &source.metadata, absolute)?;
        }
        output.push_str("M  V30 END CTAB\n");
    } else {
        properties(&mut output, graph, valences, &degrees, singlets)?;
    }
    if !reaction {
        output.push_str("M  END\n");
    }
    Ok(output)
}

fn collections(output: &mut String, metadata: &Metadata, absolute: bool) -> Result<(), Error> {
    // Mixed enhanced stereo needs explicit ABS members, including a wholly
    // absolute participant alongside another participant's relative group.
    let groups = if absolute {
        let mut grouped_atoms = HashSet::new();
        let mut grouped_bonds = HashSet::new();
        let mut groups = Vec::new();
        for group in metadata.groups.iter().filter(|group| group.kind != 0) {
            grouped_atoms.extend(group.atoms.iter().copied());
            grouped_bonds.extend(group.bonds.iter().copied());
            let mut group = group.clone();
            group.bonds.retain(|&index| {
                metadata
                    .bonds
                    .get(index)
                    .is_some_and(|bond| matches!(bond.stereo, 6 | 7))
            });
            // Drawing labels are global, including across RXN participants.
            // The plain writer instead follows RDKit's default renumbering.
            if group.write_id == 0 {
                group.write_id = group.read_id;
            }
            groups.push(group);
        }
        let ungrouped = StereoGroup {
            atoms: metadata
                .atoms
                .iter()
                .enumerate()
                .filter_map(|(index, atom)| {
                    (matches!(atom.chiral_tag, 1 | 2 | 5) && !grouped_atoms.contains(&index))
                        .then_some(index)
                })
                .collect(),
            bonds: metadata
                .bonds
                .iter()
                .enumerate()
                .filter_map(|(index, bond)| {
                    (matches!(bond.stereo, 6 | 7) && !grouped_bonds.contains(&index))
                        .then_some(index)
                })
                .collect(),
            ..StereoGroup::default()
        };
        if !ungrouped.atoms.is_empty() || !ungrouped.bonds.is_empty() {
            groups.insert(0, ungrouped);
        }
        groups
    } else {
        metadata.groups.clone()
    };
    if groups.is_empty() {
        return Ok(());
    }
    let mut used = [HashSet::new(), HashSet::new(), HashSet::new()];
    for group in &groups {
        if group.kind != 0 && group.write_id != 0 {
            used.get_mut(usize::from(group.kind))
                .ok_or_else(|| invalid("Unknown stereo group kind"))?
                .insert(group.write_id);
        }
    }
    let mut next = [1u32; 3];
    output.push_str("M  V30 BEGIN COLLECTION\n");
    for group in &groups {
        let mut line = match group.kind {
            0 => String::from("M  V30 MDLV30/STEABS"),
            kind @ (1 | 2) => {
                let mut id = group.write_id;
                if id == 0 {
                    let index = usize::from(kind);
                    let used_ids = used
                        .get_mut(index)
                        .ok_or_else(|| invalid("Unknown stereo group kind"))?;
                    let next_id = next
                        .get_mut(index)
                        .ok_or_else(|| invalid("Unknown stereo group kind"))?;
                    while used_ids.contains(next_id) {
                        *next_id = next_id
                            .checked_add(1)
                            .ok_or_else(|| invalid("Stereo group IDs exhausted"))?;
                    }
                    id = *next_id;
                    used_ids.insert(id);
                }
                format!(
                    "M  V30 MDLV30/STE{}{id}",
                    if kind == 1 { "REL" } else { "RAC" }
                )
            }
            _ => return Err(invalid("Unknown stereo group kind")),
        };
        collection_list(output, &mut line, "ATOMS", &group.atoms)?;
        // RDKit's reference writer emits only atom members. Absolute drawing
        // exchange can also retain configured axes supplied by a caller.
        if absolute && !group.bonds.is_empty() {
            collection_list(output, &mut line, "BONDS", &group.bonds)?;
        }
        writeln!(output, "{line}")?;
    }
    output.push_str("M  V30 END COLLECTION\n");
    Ok(())
}

fn collection_list(
    output: &mut String,
    line: &mut String,
    kind: &str,
    members: &[usize],
) -> Result<(), Error> {
    write!(line, " {kind}=({}", members.len())?;
    for &member in members {
        let item = (member + 1).to_string();
        if line.len() + 1 + item.len() > 78 {
            writeln!(output, "{line} -")?;
            *line = String::from("M  V30 ");
        } else {
            line.push(' ');
        }
        line.push_str(&item);
    }
    line.push(')');
    Ok(())
}

fn nondefault_valence(atom: &Atom, cache: &Valence, degree: usize) -> Result<u32, Error> {
    let nondefault = if atom.radical_electrons != 0 {
        true
    } else if matches!(atom.atomic_number, 0 | 1 | 5..=9 | 15..=17 | 35 | 53) {
        if atom.no_implicit {
            let effective = usize::try_from(i16::from(atom.atomic_number) - i16::from(atom.charge))
                .map_err(|_| invalid("Charge gives an invalid effective element"))?;
            let default = at(ELEMENTS, effective)?
                .valences
                .first()
                .ok_or_else(|| invalid("Missing default valence"))?;
            i64::from(cache.explicit_valence) != i64::from(*default)
        } else {
            false
        }
    } else {
        true
    };
    Ok(if !nondefault {
        0
    } else if degree == 0 && atom.explicit_hydrogens == 0 && cache.implicit_hydrogens == 0 {
        15
    } else {
        cache
            .explicit_valence
            .checked_add(cache.implicit_hydrogens)
            .ok_or_else(|| invalid("MOL total valence overflow"))?
            % 15
    })
}

fn radical_code(atom: &Atom, cache: &Valence, degree: usize, singlet: bool) -> Option<i32> {
    // Readers infer a triplet on a bare isolated atom, so only a singlet needs RAD there.
    (atom.radical_electrons != 0
        && (singlet
            || degree != 0
            || atom.explicit_hydrogens != 0
            || cache.implicit_hydrogens != 0))
        .then_some(if singlet {
            1
        } else if atom.radical_electrons % 2 == 1 {
            2
        } else {
            3
        })
}

fn isotope_mass(atom: &Atom) -> u16 {
    ISOTOPES
        .binary_search_by_key(&(atom.atomic_number, atom.isotope), |&(n, i, _)| (n, i))
        .ok()
        .and_then(|i| ISOTOPES.get(i))
        .map(|&(_, _, mass)| mass.round() as u16)
        .filter(|&mass| mass != 0)
        .unwrap_or(atom.isotope)
}

fn flush(output: &mut String, name: &str, values: &mut Vec<(usize, i32)>) -> Result<(), Error> {
    if !values.is_empty() {
        write!(output, "M  {name}{:3}", values.len())?;
        for (index, value) in values.drain(..) {
            write!(output, " {index:3} {value:3}")?;
        }
        output.push('\n');
    }
    Ok(())
}

fn properties(
    output: &mut String,
    graph: &Graph,
    cache: &[Valence],
    degrees: &[usize],
    singlets: &[bool],
) -> Result<(), Error> {
    let (mut charges, mut radicals, mut isotopes) = (Vec::new(), Vec::new(), Vec::new());
    for (i, atom) in graph.atoms.iter().enumerate() {
        if atom.charge != 0 {
            charges.push((i + 1, i32::from(atom.charge)));
            if charges.len() == 8 {
                flush(output, "CHG", &mut charges)?;
            }
        }
        if let Some(code) = radical_code(
            atom,
            at(cache, i)?,
            *at(degrees, i)?,
            singlets.get(i).copied().unwrap_or(false),
        ) {
            radicals.push((i + 1, code));
            if radicals.len() == 8 {
                flush(output, "RAD", &mut radicals)?;
            }
        }
        if atom.isotope != 0 {
            isotopes.push((i + 1, i32::from(atom.isotope)));
            if isotopes.len() == 8 {
                flush(output, "ISO", &mut isotopes)?;
            }
        }
    }
    flush(output, "CHG", &mut charges)?;
    flush(output, "RAD", &mut radicals)?;
    flush(output, "ISO", &mut isotopes)
}

#[cfg(test)]
mod generic_tests;
