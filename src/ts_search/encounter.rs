//! The encounter complex a 2→2 search starts from: the two reactants'
//! optimized geometries, placed for the planned bond changes and added to
//! the drawing as one 3D model.
use crate::document::Document;
use crate::models3d::{Display, EncounterComplex, ForceField, Hydrogen, Model3d, Placed};
use crate::qcdata;
use crate::reactions::ts_plan::TsPlan;
use crate::science::Launch;
use crate::xtb_data::Level;
use reshiki_optimize::ANGSTROM_PER_BOHR;
use std::collections::BTreeSet;
use std::sync::Arc;

/// A reactant's optimized frame and the drawing atom of each frame atom.
pub type ReactantFrame = (Arc<qcdata::Frame>, Vec<Option<u64>>);

/// Shown on the complex in Properties; [`Model3d::encounter`] identifies it.
pub const NOTE: &str = "Encounter complex of the reactants for the transition-state search";

/// Whether `model`, launched as `frame`, is an encounter complex placed for
/// this route and level and not yet reacted: no forming bond made, no
/// breaking bond broken, each placed hydrogen still nearer its donor.
pub fn fits(
    model: &Model3d,
    plan: &TsPlan,
    level: Level,
    free_energy: bool,
    frame: &qcdata::Frame,
) -> bool {
    let Some(complex) = &model.encounter else {
        return false;
    };
    let sources = model.frame_sources();
    let local = |id: u64| sources.iter().position(|source| *source == Some(id));
    let pairs = |pairs: &[(u64, u64)]| {
        pairs
            .iter()
            .map(|&(a, b)| Some((local(a)?, local(b)?)))
            .collect::<Option<Vec<_>>>()
            .map(|pairs| canonical(&pairs))
    };
    let moves: Option<Vec<_>> = plan
        .hydrogen_moves
        .iter()
        .map(|&(donor, acceptor)| Some([local(donor)?, local(acceptor)?]))
        .collect();
    pairs(&plan.form).as_ref() == Some(&complex.form)
        && pairs(&plan.break_).as_ref() == Some(&complex.break_)
        && moves.is_some_and(|moves| {
            moves.iter().copied().eq(complex
                .hydrogen_moves
                .iter()
                .map(|&[donor, _, acceptor]| [donor, acceptor]))
        })
        && complex.method == level.method
        && complex.solvent.as_deref() == level.solvent
        && complex.free_energy == free_energy
        && {
            let positions: Vec<f64> = frame
                .positions_angstrom
                .iter()
                .flatten()
                .map(|x| x / ANGSTROM_PER_BOHR)
                .collect();
            reshiki_optimize::ts::bonds(&frame.numbers, &positions).is_ok_and(|bonds| {
                let bonded = |a: usize, b: usize| bonds.contains(&(a.min(b), a.max(b)));
                complex.form.iter().all(|&[a, b]| !bonded(a, b))
                    && complex.break_.iter().all(|&[a, b]| bonded(a, b))
                    && complex.hydrogen_moves.iter().all(|&[donor, h, acceptor]| {
                        // A hydrogen bond to the acceptor can be as short as
                        // a perceived bond; only a nearer acceptor took it.
                        frame.numbers.get(h) == Some(&1)
                            && bonded(donor, h)
                            && !(bonded(h, acceptor)
                                && reshiki_optimize::ts::nearer_acceptor(
                                    &frame.numbers,
                                    &positions,
                                    [donor, h, acceptor],
                                ))
                    })
            })
        }
}

/// Whether `launch`, the whole model holding `atoms`, is an encounter
/// complex already in the drawing that `fits` the search, so the search
/// starts from it instead of a new one.
pub fn reuses_complex(
    doc: &Document,
    atoms: &[u64],
    launch: &Launch,
    fits: impl Fn(&Model3d, &qcdata::Frame) -> bool,
) -> bool {
    launch.atoms.iter().flatten().count() == atoms.len()
        && atoms.iter().all(|id| launch.atoms.contains(&Some(*id)))
        && doc.models.iter().any(|model| {
            atoms.first().is_some_and(|&atom| model.contains(atom)) && fits(model, &launch.frame)
        })
}

/// The moved hydrogens, (donor, hydrogen, acceptor) frame indices, of the
/// first of `models` that `fits` the search launched as `frame`: the search
/// moves them as placed.
pub fn placed_hydrogens<'a>(
    mut models: impl Iterator<Item = &'a Model3d>,
    frame: &qcdata::Frame,
    fits: impl Fn(&Model3d, &qcdata::Frame) -> bool,
) -> Vec<[usize; 3]> {
    models
        .find(|model| fits(model, frame))
        .and_then(|model| model.encounter.as_ref())
        .map(|complex| complex.hydrogen_moves.clone())
        .unwrap_or_default()
}

fn canonical(pairs: &[(usize, usize)]) -> Vec<[usize; 2]> {
    let mut pairs: Vec<_> = pairs.iter().map(|&(a, b)| [a.min(b), a.max(b)]).collect();
    pairs.sort_unstable();
    pairs
}

/// One model of both reactants, each `(frame, drawing atom of each frame
/// atom)`, with molecule B turned to meet A for the plan's bond changes,
/// recording the route and the reactants' `level`.
pub fn model(
    doc: &Document,
    reactants: &[ReactantFrame],
    plan: &TsPlan,
    level: Level,
    free_energy: bool,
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
    let bohr = |frame: &qcdata::Frame| -> Vec<f64> {
        frame
            .positions_angstrom
            .iter()
            .flatten()
            .map(|x| x / ANGSTROM_PER_BOHR)
            .collect()
    };
    let (a_positions, b_positions) = (bohr(a), bohr(b));
    let positions = [a_positions.as_slice(), &b_positions].concat();
    let index = |id: u64| ids.iter().position(|atom| *atom == Some(id));
    let pairs = |pairs: &[(u64, u64)]| {
        pairs
            .iter()
            .map(|&(x, y)| Some((index(x)?, index(y)?)))
            .collect::<Option<Vec<_>>>()
            .ok_or("a changed bond is not in the reactants")
    };
    let (mut form, mut break_) = (pairs(&plan.form)?, pairs(&plan.break_)?);
    let (drawn_form, drawn_break) = (form.clone(), break_.clone());
    // Each molecule's own bonds, in the combined numbering.
    let perceive = |numbers: &[u8], positions: &[f64]| {
        reshiki_optimize::ts::bonds(numbers, positions).map_err(|error| error.to_string())
    };
    let bonds: Vec<_> = perceive(&a.numbers, &a_positions)?
        .into_iter()
        .chain(
            perceive(&b.numbers, &b_positions)?
                .into_iter()
                .map(|(x, y)| (x + split, y + split)),
        )
        .collect();
    // Mapped hydrogens and those in a drawn change are not free to move.
    let mut used: BTreeSet<usize> = form
        .iter()
        .chain(&break_)
        .flat_map(|&(x, y)| [x, y])
        .chain(plan.mapped_hydrogens.iter().filter_map(|&id| index(id)))
        .filter(|&i| numbers.get(i) == Some(&1))
        .collect();
    let mut moves = Vec::new();
    for &(donor, acceptor) in &plan.hydrogen_moves {
        let (Some(donor), Some(acceptor)) = (index(donor), index(acceptor)) else {
            return Err("a moved hydrogen's atoms are not in the reactants".into());
        };
        let hydrogen = super::free_hydrogens(&numbers, &bonds, &used, donor)
            .next()
            .ok_or("the hydrogen donor has no free hydrogen")?;
        used.insert(hydrogen);
        break_.push((donor, hydrogen));
        form.push((acceptor, hydrogen));
        moves.push([donor, hydrogen, acceptor]);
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
    model.notes = vec![NOTE.into()];
    // The route in the model's own frame order, found by position.
    let frame = model.frame_positions();
    let local = |i: usize| {
        let point = xyz.get(i)?;
        frame.iter().position(|p| p == point)
    };
    let local_pairs = |pairs: &[(usize, usize)]| {
        pairs
            .iter()
            .map(|&(x, y)| Some((local(x)?, local(y)?)))
            .collect::<Option<Vec<_>>>()
            .map(|pairs| canonical(&pairs))
            .ok_or("the complex lost an atom")
    };
    model.encounter = Some(EncounterComplex {
        form: local_pairs(&drawn_form)?,
        break_: local_pairs(&drawn_break)?,
        hydrogen_moves: moves
            .iter()
            .map(|m| Some(m.map(local)).and_then(|[d, h, a]| Some([d?, h?, a?])))
            .collect::<Option<Vec<_>>>()
            .ok_or("the complex lost an atom")?,
        method: level.method,
        solvent: level.solvent.map(str::to_owned),
        free_energy,
    });
    Ok(model)
}

#[cfg(test)]
mod tests;
