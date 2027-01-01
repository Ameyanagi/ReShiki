//! Build and refresh energy profiles from reaction and path calculations.

use crate::document::Document;
use crate::graphics::{
    EnergyProfile, EnergyProfileSample, EnergyProfileState, EnergyProfileStateKind as Kind,
    EnergyProfileStep, EnergyUnit,
};
use crate::qcdata::{CalcResult, IrcEndpoint, IrcPath, KCAL_PER_HARTREE};
use crate::reaction_energy::{
    EndpointResult, reaction_energy_kcal, saved_reactants, separated_barrier, separated_batch,
};
use crate::reactions::{self, Reaction, Role, review::balanced_hydrogen};
use crate::science::Freshness;
use crate::xtb_data::arrow::{bound_arrow, current_plan, saved_search_stale};
use crate::xtb_data::species::Species;
use crate::xtb_data::ts::{
    card_answer, is_ts, method_name, optimized_reactant_energy, saved_search,
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Arc;

mod geometry;
#[doc(hidden)]
pub mod path;
#[doc(hidden)]
pub mod plan;
#[doc(hidden)]
pub mod run;
mod source;
#[doc(hidden)]
pub use geometry::{
    BondChanges, bond_changes, bonds, endpoint_changes, profile_geometry_from_frames, profile_side,
    stable_bonds,
};
pub use source::{
    matches_sources, source_reaction_prefix, source_reaction_prefix_from, source_reactions,
};

/// Hash the role chemistry and correspondence in drawing order. Atom
/// positions and first-seen stereo group labels survive paste renumbering.
pub fn source_key(doc: &Document, reaction: &Reaction) -> String {
    reaction_key(doc, reaction, false)
}

fn reaction_key(doc: &Document, reaction: &Reaction, legacy_resting: bool) -> String {
    let mut mapped = [HashMap::<u32, Vec<usize>>::new(), HashMap::new()];
    let mut stereo_groups = HashMap::new();
    let roles = Role::ALL.map(|role| {
        let mut participants: Vec<_> = reaction
            .participants(role)
            .iter()
            .map(|participant| {
                let atoms: Vec<_> = doc
                    .atoms
                    .iter()
                    .enumerate()
                    .filter(|(_, atom)| participant.atoms.contains(&atom.id))
                    .collect();
                (atoms, participant.coefficient)
            })
            .collect();
        participants.sort_by_key(|(atoms, _)| atoms.first().map(|(i, _)| *i));
        let side = match role {
            Role::Reactant => Some(&mut mapped[0]),
            Role::Product => Some(&mut mapped[1]),
            Role::Agent => None,
        };
        if let Some(side) = side {
            for (i, (_, atom)) in participants.iter().flat_map(|(atoms, _)| atoms).enumerate() {
                if atom.map_num != 0 {
                    side.entry(atom.map_num).or_default().push(i);
                }
            }
        }
        participants
            .into_iter()
            .map(|(atoms, coefficient)| {
                let ids: Vec<_> = atoms.iter().map(|(_, atom)| atom.id).collect();
                let baseline =
                    crate::science::baseline_with_stereo_groups(doc, &ids, |mut group| {
                        let next = stereo_groups.len() as u32 + 1;
                        group.number = *stereo_groups.entry(group).or_insert(next);
                        group
                    });
                (coefficient, baseline)
            })
            .collect::<Vec<_>>()
    });
    let [reactants, mut products] = mapped;
    let mut pairs: Vec<_> = reactants
        .into_iter()
        .filter_map(|(map, atoms)| Some((atoms, products.remove(&map)?)))
        .collect();
    pairs.sort_unstable();
    let hydrogen = balanced_hydrogen(doc, reaction);
    let chemistry = if let Some(hydrogen) = hydrogen {
        serde_json::to_vec(&(roles, pairs, hydrogen))
    } else {
        serde_json::to_vec(&(roles, pairs))
    };
    let mut hash = Sha256::new();
    hash.update(chemistry.unwrap_or_default());
    if legacy_resting {
        let baselines: Vec<_> = reactions::resting_states(doc)
            .iter()
            .map(|atoms| crate::science::baseline(doc, atoms))
            .collect();
        if !baselines.is_empty() {
            hash.update(serde_json::to_vec(&baselines).unwrap_or_default());
        }
    }
    format!("{:x}", hash.finalize())
}

/// The assessed barrier and endpoint difference in kcal/mol for a verified search.
pub fn search_energies(result: &CalcResult, refined_kcal: Option<f64>) -> Option<(f64, f64)> {
    Some((refined_kcal?, reaction_energy_kcal(result)?))
}

/// Build the profile for the resolved answer. Independent endpoint energies
/// take precedence over an assessed, current search.
pub fn resolved_profile(
    doc: &Document,
    reaction: &Reaction,
    search: Option<(&CalcResult, (f64, f64))>,
    stale: bool,
    batch: Option<&EndpointResult>,
    names: impl FnOnce() -> [String; 2],
    unit: EnergyUnit,
) -> Option<EnergyProfile> {
    if let Some(batch) = batch {
        return Some(from_endpoints(doc, reaction, batch, None, names(), unit));
    }
    let (result, (barrier, energy)) = search.filter(|_| !stale)?;
    Some(from_search(
        doc,
        reaction,
        result,
        Some(barrier),
        energy,
        None,
        names(),
        unit,
    ))
}

/// What a reaction card answers for its arrow: its search, whether the
/// drawing has changed since, the search's assessed barrier (kcal/mol),
/// and the species energies the card shows.
pub struct Answer<'a> {
    pub search: Option<&'a CalcResult>,
    pub stale: bool,
    pub refined_kcal: Option<f64>,
    pub batch: Option<&'a EndpointResult>,
}

/// Whether `arrow_profile` draws a transition-state barrier for `answer`
/// rather than endpoint energies alone.
pub fn arrow_has_barrier(doc: &Document, arrow: u64, answer: &Answer<'_>) -> bool {
    if answer.stale || answer.refined_kcal.is_none() {
        return false;
    }
    let Some(result) = answer.search else {
        return false;
    };
    if current_plan(doc, arrow).is_ok_and(|plan| plan.shape == (2, 2)) {
        return true;
    }
    answer.batch.is_none() && search_energies(result, answer.refined_kcal).is_some()
}

/// The profile placed for `reaction`, as its card answers it; the desktop
/// and the command line both place it from here. A current 2→2 saddle
/// stands between its separated species: the newest of `species_batches`
/// (newest first) that is its reference, else those saved with it, so the
/// saddle and the product share one zero.
pub fn arrow_profile<'b>(
    doc: &Document,
    reaction: &Reaction,
    answer: Answer<'_>,
    species_batches: impl IntoIterator<Item = (&'b [Species], EndpointResult)>,
    names: impl FnOnce() -> [String; 2],
    unit: EnergyUnit,
) -> Option<EnergyProfile> {
    let search = answer.search.zip(
        answer
            .search
            .and_then(|r| search_energies(r, answer.refined_kcal)),
    );
    let saddle = answer
        .search
        .filter(|_| !answer.stale)
        .zip(answer.refined_kcal)
        .filter(|_| current_plan(doc, reaction.arrow).is_ok_and(|plan| plan.shape == (2, 2)));
    let Some((result, complex)) = saddle else {
        return resolved_profile(
            doc,
            reaction,
            search,
            answer.stale,
            answer.batch,
            names,
            unit,
        );
    };
    let batch = separated_batch(doc, result, species_batches);
    let separated = batch
        .as_ref()
        .and_then(|batch| batch.totals.reactants)
        .or_else(|| saved_reactants(result))
        .and_then(|reactants| separated_barrier(result, reactants))
        .map(|(separated, _)| separated);
    if let Some(batch) = batch.or_else(|| EndpointResult::saved_separated(doc, result)) {
        let saddle = separated.map(|separated| (result, separated, complex));
        return Some(from_endpoints(doc, reaction, &batch, saddle, names(), unit));
    }
    let (_, (barrier, energy)) = search?;
    Some(from_search(
        doc,
        reaction,
        result,
        Some(barrier),
        energy,
        separated,
        names(),
        unit,
    ))
}

/// The search a reaction card answers for `arrow` from the saved results:
/// the newest one whose atoms still bind to it, or that search's parent when
/// its linked refinement found no reliable barrier; and whether the drawing
/// has changed since it ran.
pub fn saved_arrow_search(doc: &Document, arrow: u64) -> Option<(&Arc<CalcResult>, bool)> {
    let previews = reactions::Previews::new(doc);
    let latest = doc.science.results.iter().rev().find_map(|stored| {
        let result = &stored.result;
        let link = doc.science.attachment(stored.attachment)?;
        let bound = crate::xtb_data::ts::saved_search_on(&previews, arrow, result).is_some()
            && is_ts(result)
            && bound_arrow(doc, arrow, &link.atoms).is_some();
        bound.then_some(result)
    })?;
    let (result, _) = card_answer(doc, arrow, latest);
    Some((result, saved_stale(doc, result)))
}

/// Whether the drawing has changed since the saved search `result` ran.
pub fn saved_stale(doc: &Document, result: &Arc<CalcResult>) -> bool {
    doc.science
        .results
        .iter()
        .find(|stored| Arc::ptr_eq(&stored.result, result))
        .and_then(|stored| doc.science.attachment(stored.attachment))
        .is_none_or(|link| link.freshness(doc) == Freshness::Stale)
        || saved_search(result).is_none_or(|search| saved_search_stale(doc, search))
}

/// Build an arrow profile from the resolved energies and saved geometry of a search.
/// `separated`: a 2→2 search's barrier from its separated species
/// (kcal/mol), which become the zero.
#[allow(clippy::too_many_arguments)]
pub fn from_search(
    doc: &Document,
    reaction: &Reaction,
    result: &CalcResult,
    barrier: Option<f64>,
    energy: f64,
    separated: Option<f64>,
    [reactant, product]: [String; 2],
    unit: EnergyUnit,
) -> EnergyProfile {
    let barrier = barrier.filter(|e| e.is_finite());
    // The separated reactants are the zero, as on the card: the path's
    // energies move by the gap to the complex, and the path itself, traced
    // from the complex, is left out.
    let separated = barrier.zip(separated);
    let shift = separated.map_or(0., |(complex, separated)| separated - complex);
    let mut reactant = state(Kind::Reactant, reactant, 0.);
    let mut product = state(Kind::Product, product, energy + shift);
    let mut transition =
        barrier.map(|energy| state(Kind::TransitionState, "TS‡".into(), energy + shift));
    let mut samples = vec![];
    if let Some(barrier) = barrier
        && separated.is_none()
        && let Some(reference) = optimized_reactant_energy(result)
        && let Some(path) = saved_search(result).and_then(|search| search.irc.as_ref())
    {
        samples = irc_samples(path, reference, barrier, energy);
    }

    let rotation = geometry::profile_geometry(doc, result).map(|([r, ts, p], rotation)| {
        reactant.geometry = Some(r);
        if let Some(transition) = &mut transition {
            transition.geometry = Some(ts);
        }
        product.geometry = Some(p);
        rotation
    });
    let states = [Some(reactant), transition, Some(product)]
        .into_iter()
        .flatten()
        .collect();
    let mut method = method_name(result).to_owned();
    if separated.is_some() {
        method.push_str(SEPARATED_NOTE);
    }
    let mut profile = make_energy_profile(doc, reaction, method, states, samples, unit);
    profile.encounter_barrier_kcal = separated.map(|(complex, _)| complex);
    if let Some(rotation) = rotation {
        profile.rotation = rotation;
    }
    profile
}

const SEPARATED_NOTE: &str = " · from the separated species";

/// Build an arrow profile from independent endpoint optimizations.
/// `saddle`: a 2→2 search with its barriers from these separated species
/// and from the encounter complex (kcal/mol); the first is plotted, at the
/// saddle's geometry.
pub fn from_endpoints(
    doc: &Document,
    reaction: &Reaction,
    EndpointResult { totals, frames }: &EndpointResult,
    saddle: Option<(&CalcResult, f64, f64)>,
    [reactant, product]: [String; 2],
    unit: EnergyUnit,
) -> EnergyProfile {
    let mut states = vec![
        state(Kind::Reactant, reactant, 0.),
        state(Kind::Product, product, totals.energy),
    ];
    for (state, frames) in states.iter_mut().zip(frames) {
        let frames: Vec<_> = frames.iter().map(Arc::as_ref).collect();
        state.geometry = profile_side(&frames);
    }
    let mut method = totals.level.label();
    if let Some((result, separated, _)) = saddle {
        let mut ts = state(Kind::TransitionState, "TS‡".into(), separated);
        ts.geometry = geometry::profile_geometry(doc, result).map(|([_, ts, _], _)| ts);
        states.insert(1, ts);
        method.push_str(SEPARATED_NOTE);
    }
    let mut profile = make_energy_profile(doc, reaction, method, states, vec![], unit);
    profile.encounter_barrier_kcal = saddle.map(|(_, _, complex)| complex);
    profile
}

fn make_energy_profile(
    doc: &Document,
    reaction: &Reaction,
    method: String,
    states: Vec<EnergyProfileState>,
    irc: Vec<EnergyProfileSample>,
    unit: EnergyUnit,
) -> EnergyProfile {
    let to = states.len() - 1;
    let step = EnergyProfileStep {
        unresolved: false,
        from: 0,
        to,
        transition: (to == 2).then_some(1),
        source: None,
        source_key: None,
        irc,
    };
    let mut profile = EnergyProfile::new(
        reaction.arrow,
        source_key(doc, reaction),
        method,
        states,
        vec![step],
    );
    profile.unit = unit;
    profile
}

pub fn state(kind: Kind, label: String, energy_kcal: f64) -> EnergyProfileState {
    let mut label = label.replace(char::is_control, " ");
    if label.len() > 256 {
        label.truncate(label.floor_char_boundary(253));
        label.push('…');
    }
    EnergyProfileState {
        kind,
        label,
        energy_kcal,
        geometry: None,
    }
}

#[derive(Clone, Copy)]
pub struct IrcSample {
    pub point: EnergyProfileSample,
    pub coordinate: f64,
    pub frame: usize,
}

pub fn irc_samples(
    path: &IrcPath,
    reference: f64,
    barrier: f64,
    product: f64,
) -> Vec<EnergyProfileSample> {
    irc_trace(path, reference, barrier).map_or_else(Vec::new, |trace| {
        iter_irc_points(
            &trace,
            [
                EnergyProfileSample {
                    x: 0.,
                    energy_kcal: 0.,
                },
                EnergyProfileSample {
                    x: 1.,
                    energy_kcal: product,
                },
            ],
        )
        .collect()
    })
}

#[doc(hidden)]
pub fn iter_irc_points(
    trace: &[IrcSample],
    [from, to]: [EnergyProfileSample; 2],
) -> impl Iterator<Item = EnergyProfileSample> {
    std::iter::once(from)
        .chain(trace.iter().map(|p| p.point))
        .chain(std::iter::once(to))
}

#[doc(hidden)]
pub fn irc_trace(path: &IrcPath, reference: f64, barrier: f64) -> Option<Vec<IrcSample>> {
    use IrcEndpoint::{Product, Reactant};
    let reversed = match path.reached {
        [Reactant, Product] => false,
        [Product, Reactant] => true,
        _ => return None,
    };
    let arc = &path.arc_lengths_sqrt_amu_bohr;
    let energies = &path.trajectory.energies_hartree;
    let &[lo, .., hi] = arc.as_slice() else {
        return None;
    };
    if arc.len() != energies.len()
        || !(1..arc.len() - 1).contains(&path.ts_index)
        || !(lo < 0. && hi > 0.)
    {
        return None;
    }
    let mut samples: Vec<_> = arc
        .iter()
        .zip(energies)
        .enumerate()
        .filter(|&(index, (&s, _))| index == path.ts_index || s != 0.)
        .map(|(index, (&s, &energy))| {
            // Leave room to connect the traced ends to the optimized states.
            let x = if index < path.ts_index {
                0.5 - 0.46 * s / lo
            } else {
                0.5 + 0.46 * s / hi
            };
            let energy_kcal = if index == path.ts_index {
                barrier
            } else {
                (energy - reference) * KCAL_PER_HARTREE
            };
            IrcSample {
                point: EnergyProfileSample {
                    x: if reversed { 1. - x } else { x },
                    energy_kcal,
                },
                coordinate: if reversed { -s } else { s },
                frame: index,
            }
        })
        .collect();
    if reversed {
        samples.reverse();
    }
    samples.dedup_by(|a, b| a.point.x == b.point.x);
    Some(samples)
}

/// Replace matching single-arrow profiles in place and keep their authored frames.
/// Returns whether any manual energy zero fell back to the default.
pub fn refresh_arrow(doc: &mut Document, fresh: EnergyProfile) -> bool {
    let mut reset = false;
    for placed in doc
        .graphics
        .iter_mut()
        .filter_map(|g| g.energy_profile.as_deref_mut())
    {
        if placed.linked
            && placed.steps.len() == 1
            && placed.source == fresh.source
            && placed.source_key == fresh.source_key
        {
            reset |= placed.relink(fresh.clone());
        }
    }
    reset
}

/// Resolve the arrow only if it has a linked single-step profile.
pub fn linked_reaction(doc: &Document, arrow: u64) -> Option<Reaction> {
    let linked = doc
        .graphics
        .iter()
        .filter_map(|g| g.energy_profile.as_deref())
        .any(|profile| profile.linked && profile.steps.len() == 1 && profile.source == Some(arrow));
    linked
        .then(|| reactions::preview(doc, arrow).ok())
        .flatten()
}

/// Whether the resolved answer belongs to the finishing endpoint batch or to
/// the result just staged in the drawing. A failed run can leave an older
/// answer on the reaction card.
pub fn is_new_arrow_answer(
    doc: &Document,
    shown: Option<&Arc<CalcResult>>,
    finishing_energy_batch: bool,
    batch: Option<&EndpointResult>,
) -> bool {
    if finishing_energy_batch {
        batch.is_some()
    } else {
        shown
            .zip(doc.science.results.last())
            .is_some_and(|(shown, stored)| Arc::ptr_eq(shown, &stored.result))
    }
}

#[cfg(test)]
mod tests;
