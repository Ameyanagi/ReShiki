//! Editable electron-flow arrows from the localized tracks of a saved path.
use super::localized::{Name, Names, named};
use super::saved_search;
use crate::arrow_anchors::{self, Pick};
use crate::arrows::{ArrowStyle, Preset};
use crate::document::Document;
use crate::qcdata::walsh::{IboCharacter, IboKind, WalshDiagram};
use crate::qcdata::{CalcResult, IrcEndpoint};
use crate::reactions::{Participant, Reaction};
use crate::xtb_data::arrow::search_reaction;

/// The drawn source and destination of one candidate arrow. A bond that does not
/// exist yet is met at the midpoint of the two atoms it will join.
fn picks(
    doc: &Document,
    drawn: &[Option<u64>],
    names: &[Name],
    from: &IboCharacter,
    to: &IboCharacter,
) -> Result<(Pick, Pick), String> {
    let (from_name, to_name) = (named(from, names), named(to, names));
    let atoms = |c: &IboCharacter| -> Result<Vec<u64>, String> {
        c.atoms
            .iter()
            .map(|&i| {
                drawn
                    .get(i)
                    .copied()
                    .flatten()
                    .filter(|&id| doc.atom(id).is_some())
                    .ok_or_else(|| match names.get(i) {
                        Some(name) => format!("{name} is not drawn"),
                        None => format!("atom {} is not drawn", i + 1),
                    })
            })
            .collect()
    };
    let bond = |a: u64, b: u64| {
        doc.bond_between(a, b).map(|_| Pick::Bond {
            a: a.min(b),
            b: a.max(b),
            fraction: 0.5,
        })
    };
    let start = atoms(from)?;
    let source = match (from.kind, start.as_slice()) {
        (IboKind::LonePair, &[a]) => Pick::Atom(a),
        (IboKind::Sigma | IboKind::Pi, &[a, b]) => {
            bond(a, b).ok_or_else(|| format!("{from_name} is not a drawn bond"))?
        }
        _ => return Err(format!("{from_name} is spread over several atoms")),
    };
    let target = match (to.kind, atoms(to)?.as_slice()) {
        (IboKind::LonePair, &[a]) => Pick::Atom(a),
        // A bond that forms is met between its two atoms.
        (IboKind::Sigma | IboKind::Pi, &[a, b]) => bond(a, b).unwrap_or(Pick::Pair { a, b }),
        _ => return Err(format!("{to_name} is spread over several atoms")),
    };
    Ok((source, target))
}

/// Path atoms as drawn atoms of the reactant of the result's own reaction. The
/// IRC starts at that reactant, while the attachment links the drawing the
/// search started from: a product start reaches the reactant through the drawn
/// atom map, or not at all.
pub fn reactant_atoms(
    doc: &Document,
    reaction: &Reaction,
    linked: &[Option<u64>],
) -> Option<Vec<Option<u64>>> {
    let ids: Vec<u64> = linked.iter().flatten().copied().collect();
    let holds = |side: &[Participant]| {
        ids.iter()
            .all(|id| side.iter().any(|p| p.atoms.contains(id)))
    };
    if holds(&reaction.reactants) {
        return Some(linked.to_vec());
    }
    if !holds(&reaction.products) {
        return None;
    }
    // A map number used twice on the reactant side names no single atom.
    let mut numbered = std::collections::HashMap::new();
    for (number, id) in reaction
        .reactants
        .iter()
        .flat_map(|p| &p.atoms)
        .filter_map(|&id| Some((doc.atom(id)?.map_num, id)))
        .filter(|&(number, _)| number != 0)
    {
        if numbered.insert(number, id).is_some() {
            return None;
        }
    }
    let mapped: Vec<_> = linked
        .iter()
        .map(|id| numbered.get(&doc.atom((*id)?)?.map_num).copied())
        .collect();
    mapped.iter().any(Option::is_some).then_some(mapped)
}

/// The drawn reactant atom of each of the path's `atoms`, or why there is none.
fn drawn_atoms(
    doc: &Document,
    result: &CalcResult,
    attachment: u64,
    atoms: usize,
) -> Result<Vec<Option<u64>>, &'static str> {
    let linked = doc
        .science
        .attachment(attachment)
        .map(|link| &link.atoms)
        .filter(|linked| linked.len() == atoms)
        .ok_or("No arrows placed: the path atoms no longer match the drawing")?;
    saved_search(result)
        .and_then(|search| search.arrow)
        .and_then(|arrow| search_reaction(doc, arrow).ok())
        .and_then(|reaction| reactant_atoms(doc, &reaction, linked))
        .ok_or("Arrows go on the reactant · draw it or map the reaction")
}

/// Drawn reactant map numbers for the track labels and skipped-arrow messages.
/// Fall back to marked path indices for unlinked atoms or ambiguous numbering.
pub fn names(doc: &Document, result: &CalcResult, attachment: Option<u64>) -> Names {
    let numbers = saved_search(result)
        .and_then(|search| search.irc.as_ref())
        .map_or(&[][..], |path| &path.trajectory.numbers[..]);
    let drawn = attachment.and_then(|id| drawn_atoms(doc, result, id, numbers.len()).ok());
    atom_names(doc, numbers, drawn.as_deref().unwrap_or_default())
}

pub(crate) fn atom_names(doc: &Document, numbers: &[u8], drawn: &[Option<u64>]) -> Names {
    let mapped: Vec<Option<u32>> = (0..numbers.len())
        .map(|i| {
            drawn
                .get(i)
                .copied()
                .flatten()
                .and_then(|id| doc.atom(id))
                .map(|atom| atom.map_num)
                .filter(|&number| number != 0)
        })
        .collect();
    let distinct = {
        let mut seen = std::collections::HashSet::new();
        mapped.iter().flatten().all(|&number| seen.insert(number))
    };
    numbers
        .iter()
        .zip(&mapped)
        .enumerate()
        .map(|(i, (&z, &number))| {
            let symbol = crate::editing::ELEMENTS
                .get(usize::from(z).wrapping_sub(1))
                .copied()
                .unwrap_or("?");
            let (number, drawn) = match number {
                Some(number) if distinct => (number, true),
                _ => (i as u32 + 1, false),
            };
            Name {
                symbol,
                number,
                drawn,
            }
        })
        .collect()
}

/// IDs of newly created arrows and a reason for each skipped candidate, in track order.
#[derive(Debug)]
pub struct Placement {
    pub placed: Vec<u64>,
    pub skipped: Vec<String>,
}

/// Resolve the drawing before starting any single-point calculations.
pub(crate) fn preflight(
    doc: &Document,
    result: &CalcResult,
    attachment: u64,
) -> Result<Vec<Option<u64>>, String> {
    let path = saved_search(result)
        .and_then(|search| search.irc.as_ref())
        .filter(|path| path.reached[0] == IrcEndpoint::Reactant)
        .ok_or("Arrows need a path that starts at the reactant")?;
    drawn_atoms(doc, result, attachment, path.trajectory.numbers.len()).map_err(str::to_owned)
}

/// Place all candidates whose endpoints can be anchored on the drawn reactant.
/// A global path or attachment error leaves the drawing untouched.
pub fn place(
    doc: &mut Document,
    result: &CalcResult,
    attachment: u64,
    diagram: &WalshDiagram,
    names: &[Name],
) -> Result<Placement, String> {
    let drawn = preflight(doc, result, attachment)?;
    Ok(place_on(doc, &drawn, diagram, names))
}

/// Place candidates using the mapping from `preflight` on the same drawing.
pub(crate) fn place_on(
    doc: &mut Document,
    drawn: &[Option<u64>],
    diagram: &WalshDiagram,
    names: &[Name],
) -> Placement {
    let (mut placed, mut skipped) = (vec![], vec![]);
    for (rank, track) in diagram.ibos.iter().enumerate() {
        let Some((from, to)) = diagram.curly_arrow(rank) else {
            continue;
        };
        // One α or β electron moves along a fishhook; a closed-shell pair along a curved arrow.
        let preset = if track.spin.is_some() {
            Preset::Fishhook
        } else {
            Preset::Curved
        };
        match picks(doc, drawn, names, from, to).and_then(|(source, target)| {
            arrow_anchors::create(doc, &source, &target, preset, ArrowStyle::preset(preset))
        }) {
            Ok(id) => placed.push(id),
            Err(why) => skipped.push(format!(
                "{} → {}: {why}",
                named(from, names),
                named(to, names)
            )),
        }
    }

    Placement { placed, skipped }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrow_anchors::Target;
    use crate::qcdata::Spin;
    use std::sync::Arc;

    const CLAISEN: &[u8] =
        include_bytes!("../../tests/fixtures/transition-state-endpoints/claisen-desktop-save.rsk");

    #[test]
    fn unavailable_localization_still_has_a_valid_drawing_link() {
        let mut doc = Document::from_native_file(CLAISEN).unwrap();
        let stored = &doc.science.results[0];
        let (result, attachment) = (stored.result.clone(), stored.attachment);
        let path = saved_search(&result).unwrap().irc.as_ref().unwrap();
        let mut diagram = path.orbitals.get().unwrap();
        let diagram = Arc::make_mut(&mut diagram);
        diagram.ibos.clear();
        diagram.ibo_warning = Some("IBOs unavailable: fractional occupations at frame 0".into());
        let before = doc.arrows.len();
        let placement = place(&mut doc, &result, attachment, diagram, &[]).unwrap();
        assert!(placement.placed.is_empty() && placement.skipped.is_empty());
        assert_eq!(doc.arrows.len(), before);
    }

    #[test]
    fn product_attachment_on_the_second_ts_arrow_targets_the_outer_reactant() {
        let mut doc = Document::from_native_file(CLAISEN).unwrap();
        // Replace the fixture's explicit outer roles with the two drawn half-steps.
        doc.reactions.clear();
        let previews = crate::reactions::Previews::new(&doc);
        doc.reactions = vec![previews.raw(19).unwrap(), previews.raw(20).unwrap()];
        let stored = &mut doc.science.results[0];
        let search = Arc::make_mut(&mut stored.result)
            .run
            .as_mut()
            .unwrap()
            .transition_state
            .as_mut()
            .unwrap();
        search.arrow = Some(20);
        let mut diagram = search.irc.as_ref().unwrap().orbitals.get().unwrap();
        let tracks = &mut Arc::make_mut(&mut diagram).ibos;
        tracks[0].spin = Some(Spin::Alpha);
        tracks[1].spin = Some(Spin::Beta);
        let (result, attachment) = (stored.result.clone(), stored.attachment);
        for (slot, id) in doc.science.attachments[0].atoms.iter_mut().zip(13..=18) {
            *slot = Some(id);
        }

        let names = names(&doc, &result, Some(attachment));
        let before = doc.arrows.len();
        let placement = place(&mut doc, &result, attachment, &diagram, &names).unwrap();
        assert!(placement.skipped.is_empty(), "{placement:?}");
        let added = &doc.arrows[before..];
        assert_eq!(
            placement.placed,
            added.iter().map(|a| a.id).collect::<Vec<_>>()
        );
        assert_eq!(added.len(), 3);
        assert_eq!(added[0].kind, Preset::Fishhook.kind());
        assert_eq!(added[1].kind, Preset::Fishhook.kind());
        assert_eq!(added[2].kind, Preset::Curved.kind());
        assert_eq!(
            added[1].end_anchor.as_ref().unwrap().target,
            Target::Pair { a: 1, b: 6 }
        );
        for arrow in added {
            for anchor in [&arrow.start_anchor, &arrow.end_anchor] {
                assert!(
                    anchor
                        .as_ref()
                        .unwrap()
                        .target
                        .atoms()
                        .all(|id| (1..=6).contains(&id))
                );
            }
        }
        assert!(Arc::ptr_eq(&doc.science.results[0].result, &result));
        assert_eq!(doc.reactions.len(), 2);
        assert_eq!(doc.reactions[0].products, doc.reactions[1].reactants);
    }

    #[test]
    fn undrawn_atoms_skip_only_their_tracks_and_mismatched_links_reject_the_whole_edit() {
        let mut doc = Document::from_native_file(CLAISEN).unwrap();
        let stored = &doc.science.results[0];
        let (result, attachment) = (stored.result.clone(), stored.attachment);
        let path = saved_search(&result).unwrap().irc.as_ref().unwrap();
        let diagram = path.orbitals.get().unwrap();
        doc.science.attachments[0].atoms[5] = None;
        let names = names(&doc, &result, Some(attachment));
        let placement = place(&mut doc, &result, attachment, &diagram, &names).unwrap();
        assert_eq!(placement.placed.len(), 1);
        assert_eq!(
            placement.skipped,
            [
                "π C5=C#6 → π C4=C5: C#6 is not drawn",
                "π C1=C2 → σ C1–C#6: C#6 is not drawn",
            ]
        );
        doc.science.attachments[0].atoms.pop();
        let before = doc.arrows.len();
        assert_eq!(
            place(&mut doc, &result, attachment, &diagram, &names).unwrap_err(),
            "No arrows placed: the path atoms no longer match the drawing"
        );
        assert_eq!(doc.arrows.len(), before);
    }

    #[test]
    fn mapping_both_products_of_a_substitution_reaches_both_reactants() {
        let mut doc = Document::from_native_file(include_bytes!(
            "../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
        ))
        .unwrap();
        doc.reactions.clear();
        for (reactant, product, number) in [(1, 13, 10), (2, 14, 20), (3, 18, 30)] {
            doc.atom_mut(reactant).unwrap().map_num = number;
            doc.atom_mut(product).unwrap().map_num = number;
        }
        let reaction = search_reaction(&doc, 20).unwrap();
        assert_eq!(
            reactant_atoms(&doc, &reaction, &[Some(13), Some(14), Some(18), None]),
            Some(vec![Some(1), Some(2), Some(3), None])
        );
        assert_eq!(reactant_atoms(&doc, &reaction, &[Some(1), Some(18)]), None);
    }
}
