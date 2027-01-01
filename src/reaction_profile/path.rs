//! Build energy profiles for discovered paths and multistep reaction schemes.
use super::plan::{Level, Plan, RestingState, Term, sum_energy};
use super::{profile_geometry_from_frames, profile_side};
use crate::document::Document;
use crate::graphics::{
    EnergyProfile, EnergyProfileGeometry, EnergyProfileKind, EnergyProfileStateKind as Kind,
    EnergyProfileStep, EnergyUnit,
};
use crate::qcdata::{CalcResult, Frame, KCAL_PER_HARTREE, Settings};
use crate::reaction_energy::{reaction_energy_kcal, reaction_gibbs_kcal};
use crate::xtb_data::{
    Level as CalcLevel,
    arrow::{saved_search_stale, scheme_preview as preview},
    species::drawn_name,
    ts::{DiscoveredMinimum, DiscoveredPath, saved_search},
};
use std::sync::Arc;

/// Prepare the plan and result row for a single-arrow discovered search.
/// The returned flag records whether the search requested free energy.
pub fn from_search(
    doc: &Document,
    arrow: u64,
    result: &Arc<CalcResult>,
    path: &DiscoveredPath,
    name: impl FnMut(&[u64]) -> Option<String>,
) -> Option<(Plan, StepValue, bool)> {
    let search = saved_search(result)?;
    if saved_search_stale(doc, search) {
        return None;
    }
    let mut plan = Plan::single(doc, arrow).ok()?;
    plan.resolve_names(doc, name);
    let Settings::Xtb(settings) = &result.settings else {
        return None;
    };
    let level = CalcLevel {
        method: search.method,
        ..CalcLevel::of(settings)
    };
    let mut value = StepValue::empty(arrow, level);
    value.ts = Some(Arc::clone(result));
    value.energy = reaction_energy_kcal(result);
    value.gibbs = reaction_gibbs_kcal(result);
    value.transition_state_requested = true;
    value.discovered = Some(path.clone());
    Some((plan, value, search.free_energy))
}

/// Refresh linked path and scheme figures in a staged document, using the
/// drawing before the store to resolve their sources. Returns whether any
/// authored zero fell back to the default.
///
/// An interactive caller can apply its live reference to the fresh profiles
/// before relinking. Pass a no-op closure when using the calculation reference.
pub fn refresh_linked(
    doc: &mut Document,
    drawing: &Document,
    plan: &Plan,
    report: &Report,
    unit: EnergyUnit,
    apply_reference: impl Fn(&mut EnergyProfile),
) -> bool {
    let electronic = std::cell::OnceCell::new();
    let gibbs = std::cell::OnceCell::new();
    let mut reset = false;
    for figure in doc
        .graphics
        .iter_mut()
        .filter_map(|g| g.energy_profile.as_deref_mut())
    {
        if !plan.follows(drawing, figure) {
            continue;
        }
        let free = figure.energy_kind == EnergyProfileKind::Gibbs;
        let cache = if free { &gibbs } else { &electronic };
        let fresh = cache.get_or_init(|| {
            let mut profile = build(drawing, plan, report, free, unit)
                .filter(|profile| profile.states.len() <= EnergyProfile::MAX_STATES)?;
            apply_reference(&mut profile);
            Some(profile)
        });
        if let Some(fresh) = fresh {
            reset |= figure.relink(fresh.clone());
        }
    }
    reset
}

/// Every level describes the same chemical inventory, including co-reactants
/// waiting for later steps and coproducts retained from earlier steps.
pub fn build(
    doc: &Document,
    plan: &Plan,
    report: &Report,
    gibbs: bool,
    unit: EnergyUnit,
) -> Option<EnergyProfile> {
    let drawing = plan.source_document(doc).ok()?;
    build_from_drawing(&drawing, plan, report, gibbs, unit)
}

#[doc(hidden)]
pub fn build_from_drawing(
    doc: &Document,
    plan: &Plan,
    report: &Report,
    gibbs: bool,
    unit: EnergyUnit,
) -> Option<EnergyProfile> {
    let reaction_at = |index: usize| {
        if plan.cycle.is_some() {
            doc.reactions.get(index).cloned()
        } else {
            preview(doc, plan.steps.get(index)?.arrow).ok()
        }
    };
    let levels = profile_levels(plan, report, gibbs)?;
    let ends = single_ends(plan, report);
    let first = plan.steps.first()?;
    let reaction = reaction_at(0)?;
    let (initial, _) = levels.first()?;
    let mut reactant = super::state(Kind::Reactant, initial.label(), 0.);
    reactant.geometry = match ends {
        Some([start, _]) => profile_side(&[&start.frame]),
        None => side_geometry(plan, report, initial.terms(), None),
    };
    let mut states = vec![reactant];
    let mut steps = Vec::new();
    let mut cycle_steps = Vec::new();
    let mut rotation = None;
    for (index, step) in plan.steps.iter().enumerate() {
        let value = report.steps.get(index)?.as_ref()?;
        let (inventory, level) = levels.get(index)?;
        let (minimum, next_level) = levels.get(index + 1)?;
        let (level, next_level) = (*level, *next_level);
        let kind = if index + 1 == plan.steps.len() {
            Kind::Product
        } else {
            Kind::Intermediate
        };
        let mut state = super::state(kind, minimum.label(), next_level);
        state.geometry = match ends {
            Some([_, end]) => profile_side(&[&end.frame]),
            None => side_geometry(plan, report, minimum.terms(), None),
        };
        if let Some(path) = &value.discovered {
            let spectators = inventory.spectators(&step.reactants)?;
            // Use exactly the same separated-species reference as the ordinary scheme barrier.
            let reference = match ends {
                Some([start, _]) => start.energy(gibbs)?,
                None => {
                    sum_energy(step.reactants.iter().copied(), |index| {
                        species_energy(report.species(index)?, gibbs)
                    })? - level / KCAL_PER_HARTREE
                }
            };
            let reaction = reaction_at(index)?;
            let source_key = super::source_key(doc, &reaction);
            let mut product = Some(state);
            for (leg, pair) in path.order.array_windows::<2>().enumerate() {
                let minimum = path.minima.get(pair[1])?;
                let to_state = if leg + 2 == path.order.len() {
                    product.take()?
                } else {
                    let mut intermediate = super::state(
                        Kind::Intermediate,
                        minimum_label(minimum, doc, index, leg + 1),
                        (minimum.energy_hartree
                            + if gibbs {
                                minimum.gibbs_correction_hartree?
                            } else {
                                0.
                            }
                            - reference)
                            * KCAL_PER_HARTREE,
                    );
                    let geometry = profile_side(&[&minimum.frame]);
                    intermediate.geometry = geometry.and_then(|geometry| {
                        side_geometry(plan, report, spectators.terms(), Some(geometry))
                    });
                    intermediate
                };
                let from = states.len() - 1;
                let from_level = states.last()?.energy_kcal;
                let segment = path
                    .segments
                    .iter()
                    .find(|s| [s.reactant, s.product] == *pair);
                let mut transition = None;
                let mut samples = Vec::new();
                if let Some(segment) = segment {
                    let result = &segment.ts;
                    let saddle = result.energy_hartree?
                        + if gibbs {
                            result.thermo.as_ref()?.gibbs_correction_hartree
                        } else {
                            0.
                        };
                    let height = (saddle - reference) * KCAL_PER_HARTREE;
                    let mut state = super::state(
                        Kind::TransitionState,
                        format!("TS{}.{}‡", index + 1, leg + 1),
                        height,
                    );
                    if let Some((geometry, view)) = saddle_geometry(result, &segment.frames) {
                        state.geometry =
                            side_geometry(plan, report, spectators.terms(), Some(geometry));
                        rotation.get_or_insert(view);
                    }
                    if !gibbs
                        && let Some(irc) =
                            saved_search(result).and_then(|search| search.irc.as_ref())
                    {
                        samples = super::irc_samples(
                            irc,
                            reference + from_level / KCAL_PER_HARTREE,
                            height - from_level,
                            to_state.energy_kcal - from_level,
                        );
                        for sample in &mut samples {
                            sample.energy_kcal += from_level;
                        }
                    }
                    transition = Some(states.len());
                    states.push(state);
                }
                states.push(to_state);
                let later = !steps.is_empty();
                steps.push(EnergyProfileStep {
                    from,
                    to: states.len() - 1,
                    transition,
                    unresolved: segment.is_none(),
                    source: (later && plan.cycle.is_none()).then_some(step.arrow),
                    source_key: later.then(|| source_key.clone()),
                    irc: samples,
                });
                if plan.cycle.is_some() {
                    cycle_steps.push(index);
                }
            }
            continue;
        }
        let delta = next_level - level;
        let from = states.len() - 1;
        let verified = value.ts.as_ref().map_or_else(
            || {
                [value.barrier, value.free_barrier]
                    .into_iter()
                    .flatten()
                    .any(f64::is_finite)
            },
            |result| result.status == crate::qcdata::Status::Converged,
        );
        let unresolved = (value.transition_state_requested || value.ts.is_some()) && !verified;
        let barrier = if unresolved {
            None
        } else if gibbs {
            value.free_barrier
        } else {
            value.barrier.or_else(|| {
                let result = value.ts.as_ref()?;
                if result.status != crate::qcdata::Status::Converged {
                    return None;
                }
                let saddle = result.energy_hartree?;
                let reactant = sum_energy(step.reactants.iter().copied(), |index| {
                    species_energy(report.species(index)?, false)
                })?;
                Some((saddle - reactant) * KCAL_PER_HARTREE)
            })
        }
        .filter(|value| value.is_finite());
        let transition = barrier.map(|barrier| {
            let state = super::state(
                Kind::TransitionState,
                format!("TS{}‡", index + 1),
                level + barrier,
            );
            states.push(state);
            states.len() - 1
        });
        let mut samples = Vec::new();
        if let Some(result) = &value.ts {
            if let Some(transition) = transition
                && let Some((ts, view)) = saddle_geometry(result, &value.frames)
            {
                let spectators = inventory.spectators(&step.reactants)?;
                states.get_mut(transition)?.geometry =
                    side_geometry(plan, report, spectators.terms(), Some(ts));
                rotation.get_or_insert(view);
            }
            // IRC energies are electronic samples; Gibbs corrections exist at
            // the stationary states only, so they do not define a Gibbs trace.
            if !gibbs
                && let (Some(path), Some(saddle), Some(barrier)) = (
                    saved_search(result).and_then(|search| search.irc.as_ref()),
                    result.energy_hartree,
                    barrier,
                )
            {
                samples =
                    super::irc_samples(path, saddle - barrier / KCAL_PER_HARTREE, barrier, delta);
                for sample in &mut samples {
                    sample.energy_kcal += level;
                }
            }
        }
        states.push(state);
        let current = reaction_at(index)?;
        steps.push(EnergyProfileStep {
            unresolved,
            from,
            to: states.len() - 1,
            transition,
            source: (index > 0 && plan.cycle.is_none()).then_some(step.arrow),
            source_key: (index > 0).then(|| super::source_key(doc, &current)),
            irc: samples,
        });
        if plan.cycle.is_some() {
            cycle_steps.push(index);
        }
    }
    let method = report.steps.first()?.as_ref()?.level.label();
    let mut figure = EnergyProfile::new(
        plan.cycle.unwrap_or(first.arrow),
        super::source_key(doc, &reaction),
        method,
        states,
        steps,
    );
    figure.cycle_steps = cycle_steps;
    figure.resting_source_key = plan.resting_source_key();
    figure.energy_kind = if gibbs {
        EnergyProfileKind::Gibbs
    } else {
        EnergyProfileKind::Electronic
    };
    figure.unit = unit;
    if let Some(rotation) = rotation {
        figure.rotation = rotation;
    }
    let offset = match &plan.reference {
        Some(RestingState::Level(index)) => levels.get(*index).map(|(_, energy)| *energy),
        Some(RestingState::Detached {
            species,
            complement,
        }) => {
            let energy = |index| species_energy(report.species(index)?, gibbs);
            let initial_energy = match ends {
                Some([start, _]) => start.energy(gibbs),
                None => sum_energy(initial.terms(), energy),
            };
            initial_energy
                .zip(sum_energy(
                    complement.iter().copied().chain([Term {
                        species: *species,
                        coefficient: 1,
                    }]),
                    energy,
                ))
                .map(|(initial, resting)| (resting - initial) * KCAL_PER_HARTREE)
        }
        None => None,
    };
    if let Some(offset) = offset {
        figure.set_reference(offset, "Resting state".into(), None);
    }
    Some(figure)
}

fn saddle_geometry(
    result: &CalcResult,
    frames: &[Arc<Frame>],
) -> Option<(EnergyProfileGeometry, [f32; 4])> {
    let ends = result.endpoints?;
    let frame = |hash| {
        frames
            .iter()
            .find(|frame| frame.hash() == hash)
            .map(AsRef::as_ref)
    };
    let ([_, ts, _], view) = profile_geometry_from_frames(
        result,
        frame(ends.reactant)?,
        frame(result.frame)?,
        frame(ends.product)?,
    )?;
    Some((ts, view))
}

/// A standalone search uses its optimized endpoint complexes as the energy
/// reference. Even a one-step scheme has its own separated species.
fn single_ends<'a>(plan: &Plan, report: &'a Report) -> Option<[&'a DiscoveredMinimum; 2]> {
    if plan.steps.len() != 1 || !report.species.is_empty() {
        return None;
    }
    let path = report.steps.first()?.as_ref()?.discovered.as_ref()?;
    Some([
        path.minima.get(*path.order.first()?)?,
        path.minima.get(*path.order.last()?)?,
    ])
}

fn profile_levels(plan: &Plan, report: &Report, gibbs: bool) -> Option<Vec<(Level, f64)>> {
    // The intermediate geometries carry electronic energies. A Gibbs profile
    // requires a thermal correction for every minimum on the expanded path.
    if gibbs
        && report
            .steps
            .iter()
            .flatten()
            .filter_map(|step| step.discovered.as_ref())
            .any(|path| !path.has_gibbs())
    {
        return None;
    }
    if let Some([start, end]) = single_ends(plan, report) {
        let delta = (end.energy(gibbs)? - start.energy(gibbs)?) * KCAL_PER_HARTREE;
        return energy_levels(plan, report, |_, incoming| {
            Some(if incoming.is_some() { delta } else { 0. })
        });
    }
    // Choose electronic energies if this retains the scheme's detached zero.
    // Standalone searches above use their own optimized endpoints.
    if gibbs
        && let Some(RestingState::Detached {
            species,
            complement,
        }) = &plan.reference
    {
        let available = |free| {
            std::iter::once(*species)
                .chain(complement.iter().map(|term| term.species))
                .all(|i| {
                    report
                        .species(i)
                        .and_then(|s| species_energy(s, free))
                        .is_some()
                })
        };
        if !available(true) && available(false) {
            return None;
        }
    }
    let mut reference = None;
    energy_levels(plan, report, |level, _| {
        let energy = sum_energy(level.terms(), |index| {
            species_energy(report.species(index)?, gibbs)
        })?;
        Some((energy - *reference.get_or_insert(energy)) * KCAL_PER_HARTREE)
    })
}

fn energy_levels(
    plan: &Plan,
    report: &Report,
    mut energy: impl FnMut(&Level, Option<&StepValue>) -> Option<f64>,
) -> Option<Vec<(Level, f64)>> {
    plan.levels()?
        .into_iter()
        .enumerate()
        .map(|(index, level)| {
            let incoming = if let Some(index) = index.checked_sub(1) {
                let value = report.steps.get(index)?.as_ref()?;
                if value.arrow != plan.steps.get(index)?.arrow {
                    return None;
                }
                Some(value)
            } else {
                None
            };
            let energy = energy(&level, incoming)?;
            energy.is_finite().then_some((level, energy))
        })
        .collect()
}

pub fn overall(plan: &Plan, report: &Report, gibbs: bool) -> Option<f64> {
    let mut energy = 0.;
    energy_levels(plan, report, |_, incoming| {
        if let Some(step) = incoming {
            energy += if gibbs { step.gibbs } else { step.energy }?;
        }
        Some(energy)
    })?
    .last()
    .map(|(_, energy)| *energy)
}

pub fn default_gibbs(plan: &Plan, report: &Report, preferred: bool) -> Option<bool> {
    [preferred, !preferred]
        .into_iter()
        .find(|gibbs| profile_levels(plan, report, *gibbs).is_some())
}

fn side_geometry(
    plan: &Plan,
    report: &Report,
    terms: impl IntoIterator<Item = Term>,
    saddle: Option<EnergyProfileGeometry>,
) -> Option<EnergyProfileGeometry> {
    let mut frames: Vec<&Frame> = saddle.iter().map(|geometry| &geometry.frame).collect();
    let mut count = saddle
        .as_ref()
        .map_or(0, |geometry| geometry.frame.numbers.len());
    for term in terms {
        plan.species.get(term.species)?;
        let frame = report.species(term.species)?.frame.as_ref();
        count = count.checked_add(frame.numbers.len().checked_mul(term.coefficient as usize)?)?;
        if count > crate::qcdata::MAX_CALC_ATOMS {
            return None;
        }
        frames.extend(std::iter::repeat_n(frame, term.coefficient as usize));
    }
    if frames.len() == 1 && saddle.is_some() {
        return saddle;
    }
    let mut geometry = profile_side(&frames)?;
    if let Some(saddle) = saddle {
        let count = saddle.frame.numbers.len();
        geometry
            .bonds
            .retain(|pair| pair.iter().all(|index| *index >= count));
        geometry.bonds.extend(saddle.bonds);
        geometry.forming = saddle.forming;
        geometry.breaking = saddle.breaking;
    }
    Some(geometry)
}

#[derive(Clone, Debug)]
pub struct SpeciesValue {
    pub species: usize,
    pub level: CalcLevel,
    pub frame: Arc<Frame>,
    pub result: Arc<CalcResult>,
    pub launch: Option<crate::science::Launch>,
}

#[derive(Clone, Debug)]
pub struct StepValue {
    pub arrow: u64,
    pub level: CalcLevel,
    /// Captured request provenance: a missing TS may be a failed search,
    /// whereas ordinary energy-only steps never requested a connection check.
    pub transition_state_requested: bool,
    pub ts: Option<Arc<CalcResult>>,
    pub discovered: Option<DiscoveredPath>,
    pub frames: Vec<Arc<Frame>>,
    pub launch: Option<crate::science::Launch>,
    /// All displayed quantities use kcal/mol. Missing values are never zero.
    pub energy: Option<f64>,
    pub gibbs: Option<f64>,
    pub barrier: Option<f64>,
    pub free_barrier: Option<f64>,
    pub error: Option<String>,
}

impl StepValue {
    pub fn empty(arrow: u64, level: CalcLevel) -> Self {
        Self {
            arrow,
            level,
            transition_state_requested: false,
            ts: None,
            discovered: None,
            frames: Vec::new(),
            launch: None,
            energy: None,
            gibbs: None,
            barrier: None,
            free_barrier: None,
            error: None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Report {
    pub species: Vec<SpeciesValue>,
    pub steps: Vec<Option<StepValue>>,
}

impl Report {
    pub fn species(&self, index: usize) -> Option<&SpeciesValue> {
        self.species.iter().find(|value| value.species == index)
    }

    pub fn plotted_level(
        &self,
        figure: &crate::graphics::EnergyProfile,
        level: usize,
    ) -> Option<usize> {
        if level == 0 {
            return figure.steps.first().map(|step| step.from);
        }
        let legs = self
            .steps
            .get(..level)?
            .iter()
            .try_fold(0usize, |legs, step| {
                let count = step
                    .as_ref()?
                    .discovered
                    .as_ref()
                    .map_or(1, |path| path.order.len().saturating_sub(1));
                legs.checked_add(count)
            })?;
        figure.steps.get(legs.checked_sub(1)?).map(|step| step.to)
    }
}

pub fn minimum_label(
    minimum: &DiscoveredMinimum,
    doc: &Document,
    step: usize,
    position: usize,
) -> String {
    if let Some(source) = &minimum.drawn
        && crate::science::baseline(doc, &source.atoms) == source.baseline
    {
        return drawn_name(doc, &source.atoms)
            .unwrap_or(&source.label)
            .to_owned();
    }
    format!("I{}.{position}", step + 1)
}

pub fn species_energy(value: &SpeciesValue, free: bool) -> Option<f64> {
    let energy = value
        .result
        .energy_hartree
        .filter(|energy| energy.is_finite())?;
    let correction = if free {
        if !transition_thermo(&value.result, &value.frame) {
            return None;
        }
        value.result.thermo.as_ref()?.gibbs_correction_hartree
    } else {
        0.
    };
    let energy = energy + correction;
    energy.is_finite().then_some(energy)
}

pub fn transition_thermo(result: &CalcResult, frame: &Frame) -> bool {
    crate::reaction_energy::matching_thermo(result, frame)
        && result.vibrations.as_ref().is_some_and(|v| {
            v.frequencies_cm1
                .iter()
                .all(|f| f.is_finite() && *f >= -20.)
        })
}
