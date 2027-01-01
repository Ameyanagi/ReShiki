//! Shared preparation, result storage and figure placement for calculation of a reaction scheme.
use super::{
    path::{self, Report},
    plan::{DrawnTerm, Plan, Step, Term, sum_energy},
};
use crate::{
    document::{Document, Point},
    reactions::{Participant, Reaction},
};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
mod native;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
mod output;
#[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
pub use native::{Options, Output, calculate_scheme, encounter_start};

/// A detached, calculation-only step for the existing atom-map review.
/// Original atoms retain their IDs/maps. Stoichiometric copies and the
/// balancing molecule get fresh IDs and no invented correspondence.
pub fn review_document(plan: &Plan, index: usize, doc: &Document) -> Result<Document, String> {
    if !plan.current(doc) {
        return Err("The reaction scheme changed; review the selected arrows again".into());
    }
    let drawing = plan.source_document(doc)?;
    let doc = &drawing;
    let step = plan.steps.get(index).ok_or("Unknown reaction step")?;
    let count = |side: &[Term]| {
        side.iter()
            .map(|term| u64::from(term.coefficient))
            .sum::<u64>()
    };
    if !matches!(
        (count(&step.reactants), count(&step.products)),
        (1 | 2, 1 | 2)
    ) {
        return Err(crate::reactions::review::SHAPE_NOTE.into());
    }
    let ids: Vec<_> = std::iter::once(step.arrow)
        .chain(
            step.drawn_side(false)
                .iter()
                .chain(step.drawn_side(true))
                .flat_map(|term| term.atoms.iter().copied()),
        )
        .collect();
    let mut result = crate::editing::selection(doc, &ids);
    result.reactions.clear();
    let mut used = BTreeSet::new();
    let mut copy_number = 0;
    let mut reaction = Reaction::new(step.arrow);
    reaction.reactants = review_side(
        plan,
        &mut result,
        step.drawn_side(false),
        &step.reactants,
        &mut used,
        &mut copy_number,
    )?;
    reaction.products = review_side(
        plan,
        &mut result,
        step.drawn_side(true),
        &step.products,
        &mut used,
        &mut copy_number,
    )?;
    // The reference belongs to the complete scheme. A detached review must
    // calculate this step instead of routing back into the scheme planner.
    for atom in &mut result.atoms {
        atom.resting_state = false;
    }
    result.reactions.push(reaction);
    Ok(result)
}

fn review_side(
    plan: &Plan,
    doc: &mut Document,
    drawn: &[DrawnTerm],
    balanced: &[Term],
    used: &mut BTreeSet<Vec<u64>>,
    copy_number: &mut u32,
) -> Result<Vec<Participant>, String> {
    let mut side = Vec::new();
    let mut counts = BTreeMap::<usize, u32>::new();
    for term in drawn {
        for _ in 0..term.coefficient {
            let atoms = if used.insert(term.atoms.clone()) {
                term.atoms.clone()
            } else {
                append_copy(plan, doc, term.species, copy_number)?
            };
            side.push(Participant {
                atoms,
                coefficient: 1,
            });
            let count = counts.entry(term.species).or_default();
            *count = count.checked_add(1).ok_or("The coefficient is too large")?;
        }
    }
    for term in balanced {
        let drawn = counts.get(&term.species).copied().unwrap_or(0);
        for _ in drawn..term.coefficient {
            side.push(Participant {
                atoms: append_copy(plan, doc, term.species, copy_number)?,
                coefficient: 1,
            });
        }
    }
    Ok(side)
}

fn append_copy(
    plan: &Plan,
    doc: &mut Document,
    species: usize,
    copy_number: &mut u32,
) -> Result<Vec<u64>, String> {
    let species = plan
        .species
        .get(species)
        .ok_or("Unknown reaction species")?;
    let mut copy = species.calculation.clone();
    for atom in &mut copy.atoms {
        atom.map_num = 0;
        atom.map_origin = Default::default();
    }
    *copy_number = copy_number
        .checked_add(1)
        .ok_or("Too many molecular copies")?;
    let ids: Vec<_> = copy.atoms.iter().map(|atom| atom.id).collect();
    let center = crate::editing::center(&copy, &ids);
    let anchor = doc
        .arrows
        .first()
        .map_or(Point::default(), |arrow| arrow.start);
    let offset = Point::new(
        anchor.x - center.x,
        anchor.y - center.y - 100. * *copy_number as f32,
    );
    let inserted = crate::editing::append_preserving_layout(doc, &copy, offset);
    let atoms: Vec<_> = inserted
        .into_iter()
        .filter(|id| doc.atom(*id).is_some())
        .collect();
    if atoms.len() != copy.atoms.len() {
        return Err("Could not prepare a separate molecular copy for calculation".into());
    }
    Ok(atoms)
}

/// Center a figure below its source and skip any drawings or captions in the way.
pub fn figure_below(doc: &Document, ids: &[u64], size: Point) -> Option<Point> {
    let scheme = crate::molecule_names::include_annotations(doc, ids);
    let other: Vec<_> = doc.object_ids().filter(|id| !scheme.contains(id)).collect();
    let gap = doc.drawing_style.bond_length_world;
    let mut selections = vec![scheme];
    selections.extend(crate::editing::groups(doc, &other));
    let bounds = crate::scene::selections_bounds(doc, &selections);
    let [Some((lo, hi)), rest @ ..] = bounds.as_slice() else {
        return None;
    };
    let x = lo.x + (hi.x - lo.x - size.x) * 0.5;
    let mut obstacles: Vec<_> = rest
        .iter()
        .flatten()
        .copied()
        .chain(crate::models3d::zero_order_obstacles(doc))
        .filter(|(lo, hi)| lo.x < x + size.x + gap && hi.x > x - gap)
        .collect();
    obstacles.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    let mut y = hi.y + gap;
    for (lo, hi) in obstacles {
        if lo.y < y + size.y + gap && hi.y + gap > y {
            y = hi.y + gap;
        }
    }
    Some(Point::new(x, y))
}

/// Separated species energies in hartree. These are also the zero of
/// a scheme barrier, including searches that start in an encounter complex.
pub fn side_energy(report: &Report, terms: &[Term], gibbs: bool) -> Option<f64> {
    sum_energy(terms.iter().copied(), |index| {
        path::species_energy(report.species(index)?, gibbs)
    })
}

/// Coefficients and balancing can add copies on either side of the review.
fn all_drawn(step: &Step) -> bool {
    [(false, &step.reactants), (true, &step.products)]
        .into_iter()
        .all(|(product, terms)| {
            let count: u64 = terms.iter().map(|t| u64::from(t.coefficient)).sum();
            count == step.drawn_side(product).len() as u64
        })
}

/// Store each minimum on the instance it came from. A temporary molecule
/// added during balancing owns no drawing atoms and stays in the profile.
pub fn store_results(doc: &mut Document, plan: &Plan, report: &Report) -> Vec<String> {
    store(doc, plan, report).0
}

/// A detached review may assign local maps or add atoms. Keep its profile,
/// but don't attach a search that the reaction card would immediately reject.
fn store(doc: &mut Document, plan: &Plan, report: &Report) -> (Vec<String>, Vec<usize>) {
    use crate::calculation_result::{attach_drawn_result as save, same_drawn_atoms};
    use crate::xtb_data::{arrow, ts};
    use std::sync::Arc;

    let mut errors = Vec::new();
    let mut profile_only = Vec::new();
    for value in &report.species {
        let Some(species) = plan.species.get(value.species) else {
            continue;
        };
        for atoms in &species.instances {
            if let Err(error) = save(
                doc,
                atoms,
                value.launch.as_ref(),
                &value.result,
                std::slice::from_ref(&value.frame),
            ) {
                errors.push(format!("{} · {error}", species.label));
            }
        }
    }
    // Catalytic cycle projections have no authored arrows to own searches.
    if plan.cycle.is_some() {
        return (errors, profile_only);
    }
    for (index, (step, value)) in plan.steps.iter().zip(&report.steps).enumerate() {
        let Some(value) = value else { continue };
        let (Some(ts), Some(launch)) = (&value.ts, &value.launch) else {
            continue;
        };
        // A single arrow can supply H₂ through a recorded condition. Other
        // added copies (including a missing product) have no drawing identity.
        let recorded = all_drawn(step)
            || (plan.steps.len() == 1
                && arrow::scheme_preview(doc, step.arrow).is_ok_and(|reaction| {
                    crate::reactions::review::balanced_hydrogen(doc, &reaction) == Some(1)
                }));
        if !recorded
            || ts::is_ts(ts)
                && ts::saved_search(ts).is_none_or(|search| {
                    search.arrow != Some(step.arrow)
                        || arrow::bound_arrow(doc, step.arrow, &launch.atoms) != Some(step.arrow)
                        || arrow::saved_search_stale(doc, search)
                })
        {
            profile_only.push(index);
            continue;
        }
        let reactants = step.drawn_side(false);
        let products = step.drawn_side(true);
        let together: Vec<_> = reactants
            .iter()
            .flat_map(|t| t.atoms.iter().copied())
            .collect();
        let encounter = reactants.len() == 2
            && products.len() == 2
            && same_drawn_atoms(&launch.atoms, &together);
        let mut result = Arc::clone(ts);
        let mut frames = value.frames.clone();
        let atoms = if encounter {
            // Attach the reference and frames together. Replaying a partial
            // save then compares the same result, including its endpoints.
            let ends = [reactants, products].map(|terms| {
                terms
                    .iter()
                    .map(|t| report.species(t.species).map(|v| Arc::clone(&v.frame)))
                    .collect::<Option<Vec<_>>>()
            });
            if let Some(zero) = side_energy(report, &step.reactants, false)
                && let Some(search) = Arc::make_mut(&mut result)
                    .run
                    .as_mut()
                    .and_then(|run| run.transition_state.as_mut())
            {
                let free = search.free_energy;
                search.separated_reactants_hartree = Some((
                    zero,
                    free.then(|| side_energy(report, &step.reactants, true))
                        .flatten(),
                ));
                // A barrier-only run may have no product optimizations.
                if let ([Some(left), Some(right)], Some(energy)) = (ends, value.energy) {
                    search.independent_endpoints = Some(crate::qcdata::IndependentEndpoints {
                        energy_kcal: energy,
                        gibbs_kcal: value.gibbs.filter(|_| free),
                        frames: [left, right].map(|side| {
                            let hashes = side.iter().map(|frame| frame.hash()).collect();
                            frames.extend(side);
                            hashes
                        }),
                    });
                }
            }
            &together
        } else if let Some(term) = reactants
            .iter()
            .chain(products)
            .find(|t| same_drawn_atoms(&launch.atoms, &t.atoms))
        {
            &term.atoms
        } else {
            profile_only.push(index);
            continue;
        };
        let segments = value.discovered.iter().flat_map(|p| &p.segments);
        for (result, frames) in
            std::iter::once((&result, &frames)).chain(segments.map(|s| (&s.ts, &s.frames)))
        {
            if let Err(error) = save(doc, atoms, Some(launch), result, frames) {
                errors.push(format!("Step {} · {error}", index + 1));
            }
        }
    }
    (errors, profile_only)
}
