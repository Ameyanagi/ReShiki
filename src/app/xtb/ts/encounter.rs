//! The encounter complex a 2→2 search starts from: the two reactants'
//! optimized geometries, placed for the planned bond changes and added to
//! the drawing as one 3D model.
use reshiki::document::Document;
use reshiki::models3d::{Display, ForceField, Hydrogen, Model3d, Placed};
use reshiki_optimize::ANGSTROM_PER_BOHR;

pub(super) const NOTE: &str = "Encounter complex of the reactants for the transition-state search";

/// One model of both reactants, each `(frame, drawing atom of each frame
/// atom)`, with molecule B turned to meet A for `form` and `break_`.
pub(super) fn model(
    doc: &Document,
    reactants: &[super::energy::ReactantFrame],
    form: &[(u64, u64)],
    break_: &[(u64, u64)],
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
    let placed = reshiki_optimize::ts::encounter_complex(
        &numbers,
        &positions,
        split,
        &pairs(form)?,
        &pairs(break_)?,
    )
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
    model.notes = vec![NOTE.into()];
    Ok(model)
}

#[cfg(test)]
mod tests;
