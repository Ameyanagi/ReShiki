//! The encounter complex a 2→2 search starts from: the two reactants'
//! optimized geometries, placed for the planned bond changes and added to
//! the drawing as one 3D model.
use super::ENCOUNTER_NOTE as NOTE;
use reshiki::document::Document;
use reshiki::models3d::{Display, ForceField, Hydrogen, Model3d, Placed};
use reshiki::reactions::ts_plan::TsPlan;
use reshiki_optimize::ANGSTROM_PER_BOHR;

/// The bond changes a complex was placed for, by element and atom map, kept
/// as a note on it: a later search reuses the complex only for the same
/// route.
pub(in crate::app::xtb) fn route(doc: &Document, plan: &TsPlan) -> String {
    let label = |id: u64| match doc.atom(id) {
        Some(atom) if atom.map_num > 0 => format!("{}{}", atom.element, atom.map_num),
        Some(atom) => format!("{} #{id}", atom.element),
        None => format!("#{id}"),
    };
    let list = |pairs: &[(u64, u64)], bond: &str| {
        pairs
            .iter()
            .map(|&(a, b)| format!("{}{bond}{}", label(a), label(b)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    [
        ("Forms", list(&plan.form, "···")),
        ("breaks", list(&plan.break_, "–")),
        ("moves H", list(&plan.hydrogen_moves, "→")),
    ]
    .into_iter()
    .filter(|(_, pairs)| !pairs.is_empty())
    .map(|(verb, pairs)| format!("{verb} {pairs}"))
    .collect::<Vec<_>>()
    .join("; ")
}

/// One model of both reactants, each `(frame, drawing atom of each frame
/// atom)`, with molecule B turned to meet A for the plan's bond changes.
pub(super) fn model(
    doc: &Document,
    reactants: &[super::energy::ReactantFrame],
    plan: &TsPlan,
) -> Result<Model3d, String> {
    let [(a, a_atoms), (b, b_atoms)] = reactants else {
        return Err("it needs two reactants".into());
    };
    let split = a.numbers.len();
    let ids: Vec<_> = a_atoms.iter().chain(b_atoms).copied().collect();
    let numbers: Vec<_> = a.numbers.iter().chain(&b.numbers).copied().collect();
    if a_atoms.len() != split || ids.len() != numbers.len() {
        return Err("a reactant result changed".into());
    }
    let positions: Vec<f64> = a
        .positions_angstrom
        .iter()
        .chain(&b.positions_angstrom)
        .flatten()
        .map(|x| x / ANGSTROM_PER_BOHR)
        .collect();
    let index = |id: u64| ids.iter().position(|atom| *atom == Some(id));
    let pairs = |pairs: &[(u64, u64)]| {
        pairs
            .iter()
            .map(|&(x, y)| Some((index(x)?, index(y)?)))
            .collect::<Option<Vec<_>>>()
            .ok_or("a changed bond is not in the reactants")
    };
    let (mut form, mut break_) = (pairs(&plan.form)?, pairs(&plan.break_)?);
    // A moved hydrogen is the donor's nearest free one: it breaks from the
    // donor and forms to the acceptor.
    let frame: Vec<(usize, u8, [f64; 3])> = numbers
        .iter()
        .zip(a.positions_angstrom.iter().chain(&b.positions_angstrom))
        .enumerate()
        .map(|(i, (&number, &xyz))| (i, number, xyz))
        .collect();
    for &(donor, acceptor) in &plan.hydrogen_moves {
        let (Some(&(donor, _, centre)), Some(acceptor)) =
            (index(donor).and_then(|i| frame.get(i)), index(acceptor))
        else {
            return Err("a moved hydrogen's atoms are not in the reactants".into());
        };
        let distance = |xyz: &[f64; 3]| {
            xyz.iter()
                .zip(&centre)
                .map(|(x, c)| (x - c).powi(2))
                .sum::<f64>()
        };
        let hydrogen = frame
            .iter()
            .filter(|&&(h, number, _)| {
                number == 1
                    && (h < split) == (donor < split)
                    && !form.iter().chain(&break_).any(|&(x, y)| x == h || y == h)
            })
            .min_by(|x, y| distance(&x.2).total_cmp(&distance(&y.2)))
            .ok_or("the hydrogen donor has no hydrogen")?
            .0;
        break_.push((donor, hydrogen));
        form.push((acceptor, hydrogen));
    }
    let placed =
        reshiki_optimize::ts::encounter_complex(&numbers, &positions, split, &form, &break_)
            .map_err(|error| error.to_string())?;
    let xyz: Vec<[f32; 3]> = placed
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| p.map(|x| (x * ANGSTROM_PER_BOHR) as f32))
        .collect();
    let mut atoms = Vec::new();
    let mut hydrogens = Vec::new();
    for (i, (id, &point)) in ids.iter().zip(&xyz).enumerate() {
        if let Some(id) = *id {
            atoms.push(Placed { id, xyz: point });
            continue;
        }
        // A hydrogen the drawing leaves implicit: bonded to the nearest
        // drawn atom of its own molecule.
        let parent = ids
            .iter()
            .zip(&xyz)
            .enumerate()
            .filter(|(j, _)| (*j < split) == (i < split))
            .filter_map(|(_, (id, other))| {
                let d: f32 = other.iter().zip(&point).map(|(a, b)| (a - b).powi(2)).sum();
                Some(((*id)?, d))
            })
            .min_by(|x, y| x.1.total_cmp(&y.1))
            .ok_or("a hydrogen has no drawn atom")?
            .0;
        hydrogens.push(Hydrogen { parent, xyz: point });
    }
    let mut model = Model3d::new(doc, atoms, hydrogens, ForceField::default());
    model.display = Display::Both;
    model.notes = vec![NOTE.into(), route(doc, plan)];
    Ok(model)
}

#[cfg(test)]
mod tests;
