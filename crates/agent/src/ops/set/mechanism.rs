//! Mechanism edits use decimal object IDs in place of the sketch's indices.
use super::{Document, ErrorKind, HashSet, ObjectId, OpError, Point, editable_atom};
use crate::{
    arrow_anchors::Pick,
    sketch::{self, LonePairs, MechanismKind, PartialCharge, Side},
};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Anchor {
    Atom(ObjectId),
    Bond([ObjectId; 2]),
    LonePair { atom: ObjectId, side: Side },
}

impl Anchor {
    fn pick(self, doc: &Document) -> Result<Pick, OpError> {
        let atom = |id: ObjectId| editable_atom(doc, id, "set").map(|(_, atom)| atom.id);
        match self {
            Self::Atom(id) => Ok(Pick::Atom(atom(id)?)),
            Self::Bond([a, b]) => {
                let (a, b) = (atom(a)?, atom(b)?);
                if doc.bond_between(a, b).is_none() {
                    return Err(OpError::new(
                        ErrorKind::UnknownObject,
                        format!("Bond between atoms {a} and {b} is not in the drawing"),
                    )
                    .param("set"));
                }
                Ok(Pick::Bond {
                    a: a.min(b),
                    b: a.max(b),
                    fraction: 0.5,
                })
            }
            Self::LonePair { atom: id, side } => sketch::lone_pair_pick(doc, atom(id)?, side)
                .map_err(|error| OpError::invalid(error).param("set")),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub(super) enum Around {
    Atoms(Vec<ObjectId>),
    Rectangle { rect: [f32; 4] },
}

#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(super) enum Addition {
    Marks {
        id: ObjectId,
        lone_pairs: Option<LonePairs>,
        partial: Option<PartialCharge>,
        show_carbon: Option<bool>,
    },
    Flow {
        style: MechanismKind,
        from: Anchor,
        to: Anchor,
    },
    Bracket {
        around: Around,
        superscript: String,
    },
}

pub(super) fn references(items: &[Addition], ids: &mut Vec<ObjectId>) -> Result<(), OpError> {
    let mut marked = HashSet::new();
    for item in items {
        match item {
            Addition::Marks { id, lone_pairs, .. } => {
                if !marked.insert(id) {
                    return Err(OpError::invalid("Set an atom's marks only once").param("set"));
                }
                if let Some(pairs) = lone_pairs {
                    pairs
                        .validate()
                        .map_err(|error| OpError::invalid(error).param("set.lone_pairs"))?;
                }
                ids.push(*id);
            }
            Addition::Flow { from, to, .. } => {
                for anchor in [from, to] {
                    match anchor {
                        Anchor::Atom(id) | Anchor::LonePair { atom: id, .. } => ids.push(*id),
                        Anchor::Bond(ends) => ids.extend(ends),
                    }
                }
            }
            Addition::Bracket {
                around,
                superscript,
            } => {
                sketch::validate_superscript(superscript)
                    .map_err(|error| OpError::invalid(error).param("set.superscript"))?;
                if let Around::Atoms(atoms) = around {
                    if atoms.is_empty() || atoms.iter().collect::<HashSet<_>>().len() != atoms.len()
                    {
                        return Err(OpError::invalid("Choose distinct atoms for a bracket")
                            .param("set.around"));
                    }
                    ids.extend(atoms);
                }
            }
        }
    }
    Ok(())
}

pub(super) fn draw(doc: &mut Document, items: Vec<Addition>) -> Result<Vec<ObjectId>, OpError> {
    let invalid = |error| OpError::invalid(error).param("set");
    // Attach arrows to the final marks, independent of the input order.
    for item in &items {
        if let Addition::Marks {
            id,
            lone_pairs,
            partial,
            show_carbon,
        } = item
        {
            editable_atom(doc, *id, "set.id")?;
            sketch::place_marks(doc, id.0, lone_pairs.as_ref(), *partial, *show_carbon)
                .map_err(invalid)?;
        }
    }
    let mut inserted = Vec::new();
    for item in items {
        let id = match item {
            Addition::Marks { .. } => continue,
            Addition::Flow { style, from, to } => {
                let (from, to) = (from.pick(doc)?, to.pick(doc)?);
                sketch::add_mechanism_arrow(doc, style, from, to)
            }
            Addition::Bracket {
                around,
                superscript,
            } => match around {
                Around::Atoms(ids) => {
                    let atoms = ids
                        .into_iter()
                        .map(|id| editable_atom(doc, id, "set.around").map(|(_, atom)| atom.id))
                        .collect::<Result<Vec<_>, _>>()?;
                    sketch::bracket_atoms(doc, &atoms, &superscript)
                }
                Around::Rectangle {
                    rect: [x, y, right, bottom],
                } => sketch::bracket_rect(
                    doc,
                    Point::new(x, y),
                    Point::new(right, bottom),
                    &superscript,
                ),
            },
        }
        .map_err(invalid)?;
        inserted.push(ObjectId(id));
    }
    Ok(inserted)
}
