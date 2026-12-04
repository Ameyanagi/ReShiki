//! Cage strokes share ordinary crossings and layers with other molecules.
use super::{
    Primitive,
    cage_bonds::{CageBonds, CageInk},
};
use crate::{
    crossings::{Gap, Rails},
    document::Document,
    palette::Color,
    rear_opacity::Paint,
};

pub(super) fn gaps(
    doc: &Document,
    opacity: &Paint,
    cage: &CageBonds,
    ink: &CageInk,
) -> Vec<Vec<Gap>> {
    let Some(first) = doc.bonds.iter().find(|bond| cage.contains(bond)) else {
        return crate::crossings::gaps_with_opacity(doc, opacity);
    };
    if doc.bonds.iter().all(|bond| cage.same_cage(first, bond)) {
        return vec![Vec::new(); doc.bonds.len()];
    }
    let rails: Vec<_> = doc
        .bonds
        .iter()
        .enumerate()
        .map(|(index, bond)| {
            cage.contains(bond)
                .then(|| Rails::from_segments(doc, bond, ink.strokes(index)))
        })
        .collect();
    crate::crossings::gaps_with_rails(doc, opacity, |a, b| cage.same_cage(a, b), &rails)
}

/// Cut each line independently: a path may contain the outer and inner
/// rails, whose crossing intervals belong to their own offsets.
pub(super) fn bond_parts(ink: &CageInk, index: usize, gaps: &[Gap]) -> Vec<Primitive> {
    let parts = ink.bond_parts(index);
    if gaps.is_empty() {
        return parts;
    }
    parts
        .into_iter()
        .flat_map(|part| {
            let Primitive::Path {
                commands,
                style,
                filled,
            } = part
            else {
                return vec![part];
            };
            commands
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|line| {
                    crate::crossings::cut(
                        vec![Primitive::Path {
                            commands: line.to_vec(),
                            style: style.clone(),
                            filled,
                        }],
                        gaps,
                    )
                })
                .collect()
        })
        .collect()
}

pub(super) struct Layer {
    pub(super) bonds: Vec<usize>,
    pub(super) junctions: Vec<crate::bond_joins::Junction>,
    pub(super) rear: Vec<Primitive>,
    pub(super) front: Vec<Primitive>,
}

/// Bucket bonds and junction sectors once. Ordinary scenes keep one pass;
/// explicit layers in mixed scenes also place foreign ink above cage ink.
pub(super) fn layers(
    doc: &Document,
    cage: &CageBonds,
    ink: CageInk,
    joins: &crate::bond_joins::Joins<'_>,
    gaps: &[Vec<Gap>],
) -> Vec<Layer> {
    let layered = doc.bonds.iter().any(|bond| cage.contains(bond));
    if !layered {
        return vec![Layer {
            bonds: (0..doc.bonds.len()).collect(),
            junctions: joins.junctions(),
            rear: Vec::new(),
            front: Vec::new(),
        }];
    }
    let mut layers = std::collections::BTreeMap::new();
    for (index, bond) in doc.bonds.iter().enumerate() {
        layers
            .entry(bond.z_order)
            .or_insert_with(|| Layer {
                bonds: Vec::new(),
                junctions: Vec::new(),
                rear: Vec::new(),
                front: Vec::new(),
            })
            .bonds
            .push(index);
    }
    for junction in joins.junctions() {
        let mut parts = std::collections::BTreeMap::<_, Vec<_>>::new();
        for (index, points) in junction.parts {
            if let Some(bond) = doc.bonds.get(index)
                && !cage.contains(bond)
            {
                parts.entry(bond.z_order).or_default().push((index, points));
            }
        }
        for (key, parts) in parts {
            if let Some(layer) = layers.get_mut(&key) {
                layer.junctions.push(crate::bond_joins::Junction {
                    color: junction.color,
                    underlay: junction.underlay,
                    parts,
                });
            }
        }
    }
    let uncut = doc
        .bonds
        .iter()
        .enumerate()
        .all(|(index, bond)| !cage.contains(bond) || gaps.get(index).is_none_or(Vec::is_empty));
    if layers.len() == 1
        && uncut
        && let Some(layer) = layers.values_mut().next()
    {
        let (rear, front) = ink.paint();
        layer.rear.extend(rear);
        layer.front.extend(front);
    } else {
        for layer in layers.values_mut() {
            (layer.rear, layer.front) = paint(&ink, gaps, &layer.bonds);
        }
    }
    layers.into_values().collect()
}

fn paint(ink: &CageInk, gaps: &[Vec<Gap>], bonds: &[usize]) -> (Vec<Primitive>, Vec<Primitive>) {
    let (mut rear, mut seen) = (Vec::new(), Vec::new());
    for &index in bonds {
        let gaps = gaps.get(index).map(Vec::as_slice).unwrap_or_default();
        for part in bond_parts(ink, index, gaps) {
            let target = if matches!(&part, Primitive::Path { style, .. } if style.stroke == Color::Ink)
            {
                &mut seen
            } else {
                &mut rear
            };
            append(target, part);
        }
    }
    (rear, seen)
}

/// Keep the normal two path batches for a cage, even when its individual
/// strokes have acquired crossing gaps.
fn append(out: &mut Vec<Primitive>, part: Primitive) {
    if let (
        Some(Primitive::Path {
            commands,
            style,
            filled,
        }),
        Primitive::Path {
            commands: next,
            style: next_style,
            filled: next_filled,
        },
    ) = (out.last_mut(), &part)
        && *style == *next_style
        && *filled == *next_filled
    {
        commands.extend_from_slice(next);
    } else {
        out.push(part);
    }
}
