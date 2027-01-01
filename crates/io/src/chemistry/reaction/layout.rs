//! Stage reaction participants, laying out only those without input coordinates.
use super::{Drawing, Error, Imported, SmilesReaction, document, invalid, molfile};
use crate::{
    chemistry::{RDKIT_VERSION, kekulize::Direction, stereo::Point3},
    reactions::Role,
};

struct Part {
    source: molfile::Imported,
    role: Role,
    pending: bool,
    attachments: Vec<bool>,
    properties: Vec<Vec<(Vec<u8>, Vec<u8>)>>,
}

pub(crate) struct Layout {
    parts: Vec<Part>,
}

#[derive(serde::Serialize)]
pub(crate) struct Request<'a> {
    molecule: &'a document::Molecule,
    file: &'a molfile::FileAnnotations,
    atom_properties: &'a [Vec<(Vec<u8>, Vec<u8>)>],
}
impl<'a> Request<'a> {
    pub(crate) fn molecule(&self) -> &'a document::Molecule {
        self.molecule
    }
    pub(crate) fn atom_properties(&self) -> &'a [Vec<(Vec<u8>, Vec<u8>)>] {
        self.atom_properties
    }
}

impl SmilesReaction {
    /// Match molecular import's fresh drawing when CX paint cannot describe
    /// this bond order. Keep this opt-in so strict reaction reading and its
    /// existing layout callers retain the original directions.
    pub(crate) fn drop_undrawable_wedges(&mut self) -> Vec<String> {
        let mut notices = Vec::new();
        for (role, row) in [
            (Role::Reactant, &mut self.reactants),
            (Role::Agent, &mut self.agents),
            (Role::Product, &mut self.products),
        ] {
            for (index, part) in row.iter_mut().enumerate() {
                let state = &mut part.prepared.state;
                for (bond, direction) in state.graph.bonds.iter().zip(&mut state.directions) {
                    if matches!(bond.order, 1 | 4) {
                        continue;
                    }
                    let flag = match direction {
                        Direction::Wedge => "wU",
                        Direction::Hash => "wD",
                        _ => continue,
                    };
                    *direction = Direction::None;
                    let kind = match bond.order {
                        2 => "double",
                        3 => "triple",
                        5 => "dative",
                        _ => "non-single",
                    };
                    notices.push(format!(
                        "Ignored CXSMILES {flag} on the {kind} bond between atoms {} and {} in {role:?} {}. The bond was imported without a stereo mark.",
                        bond.a.min(bond.b) + 1, bond.a.max(bond.b) + 1, index + 1
                    ));
                }
            }
        }
        notices
    }

    pub(crate) fn layout(self) -> Result<Layout, Error> {
        let mut parts = Vec::new();
        let mut next_id = 1u64;
        for (role, row) in [
            (Role::Reactant, self.reactants),
            (Role::Agent, self.agents),
            (Role::Product, self.products),
        ] {
            for mut part in row {
                let n = part.prepared.state.graph.atoms.len();
                let end = next_id
                    .checked_add(u64::try_from(n).map_err(|_| Error::Limit)?)
                    .ok_or(Error::Limit)?;
                let conformer = part.conformers.into_iter().next();
                let pending = conformer.is_none();
                let is_3d = conformer.as_ref().is_some_and(|c| c.is_3d);
                // Axial flags were read before sanitization; without input XY,
                // redraw wedges from that stereo and the tags (#1048).
                // A kept wavy flag still prevents the redraw (#1049).
                let directions = &mut part.prepared.state.directions;
                if pending && !directions.contains(&Direction::Unknown) {
                    for (bond, direction) in part.prepared.state.graph.bonds.iter().zip(directions)
                    {
                        if matches!(bond.order, 1 | 4)
                            && matches!(direction, Direction::Wedge | Direction::Hash)
                        {
                            *direction = Direction::None;
                        }
                    }
                }
                let source = molfile::Imported {
                    molecule: document::Molecule {
                        rdkit_version: RDKIT_VERSION,
                        ids: (next_id..end).collect(),
                        positions: conformer
                            .map_or_else(|| vec![Point3::default(); n], |c| c.positions),
                        state: part.prepared.state,
                    },
                    annotations: molfile::FileAnnotations {
                        generic: Default::default(),
                        link_ends: Vec::new(),
                        superatoms: Vec::new(),
                        chemdraw_directions: Vec::new(),
                        singlets: vec![false; n],
                        attachments: Vec::new(),
                        is_3d,
                        attachment_points: vec![None; n],
                        dummy_labels: part.prepared.dummy_labels,
                        notices: Vec::new(),
                    },
                };
                document::validate_molecule(&source.molecule)?;
                next_id = end;
                parts.push(Part {
                    source,
                    role,
                    pending,
                    attachments: part.reaction_attachments,
                    properties: part.reaction_properties,
                });
            }
        }
        Ok(Layout { parts })
    }
}
impl Layout {
    pub(crate) fn requests(&self) -> impl Iterator<Item = Request<'_>> {
        self.parts.iter().filter(|p| p.pending).map(|p| Request {
            molecule: &p.source.molecule,
            file: &p.source.annotations,
            atom_properties: &p.properties,
        })
    }

    pub(crate) fn finish(self, positions: Vec<Vec<Point3>>) -> Result<Drawing, Error> {
        let mut coordinates = positions.into_iter();
        let mut source = Imported {
            reactants: Vec::new(),
            products: Vec::new(),
            agents: Vec::new(),
        };
        let mut attachments = Vec::with_capacity(self.parts.len());
        for mut part in self.parts {
            if part.pending {
                let positions = coordinates
                    .next()
                    .ok_or_else(|| invalid("Missing reaction layout"))?;
                if positions.len() != part.source.molecule.ids.len() {
                    return Err(invalid("Reaction layout atom count changed"));
                }
                part.source
                    .molecule
                    .set_conformer(crate::chemistry::stereo::wedging::Conformer {
                        positions,
                        is_3d: false,
                    });
            }
            let row = match part.role {
                Role::Reactant => &mut source.reactants,
                Role::Product => &mut source.products,
                Role::Agent => &mut source.agents,
            };
            row.push(part.source);
            attachments.push(part.attachments);
        }
        if coordinates.next().is_some() {
            return Err(invalid("Unexpected reaction layout"));
        }
        // CX group numbers are global across all reaction participants.
        source.drawing_with_attachments(Some(&attachments), false)
    }
}

#[cfg(test)]
mod tests;
