//! The scheme's common-reference figure uses the same native graphic, model
//! placement, link editing and undo path as a single-arrow energy profile.
use super::plan::preview;
use super::{
    PathSource,
    plan::{Level, Plan, RestingState, Term, sum_energy},
    run::{Report, StepValue},
};
use crate::app::{
    App,
    xtb::ts::{irc, profile, thumbnails},
};
use reshiki::document::{Document, Point};
use reshiki::graphics::{
    EnergyProfile, EnergyProfileGeometry, EnergyProfileKind, EnergyProfileStateKind as Kind,
    EnergyProfileStep, EnergyUnit, Graphic, GraphicStyle,
};
use reshiki::qcdata::{CalcResult, Frame, KCAL_PER_HARTREE};
use std::sync::Arc;

/// Every level describes the same chemical inventory, including co-reactants
/// waiting for later steps and coproducts retained from earlier steps.
pub(super) fn build(
    doc: &Document,
    plan: &Plan,
    report: &Report,
    gibbs: bool,
    unit: EnergyUnit,
) -> Option<EnergyProfile> {
    let drawing = plan.source_document(doc).ok()?;
    build_from_drawing(&drawing, plan, report, gibbs, unit)
}

fn build_from_drawing(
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
    let mut reactant = profile::state(Kind::Reactant, initial.label(), 0.);
    reactant.geometry = match ends {
        Some([start, _]) => thumbnails::profile_side(&[&start.frame]),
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
        let mut state = profile::state(kind, minimum.label(), next_level);
        state.geometry = match ends {
            Some([_, end]) => thumbnails::profile_side(&[&end.frame]),
            None => side_geometry(plan, report, minimum.terms(), None),
        };
        if let Some(path) = &value.discovered {
            let spectators = inventory.spectators(&step.reactants)?;
            // Use exactly the same separated-species reference as the ordinary scheme barrier.
            let reference = match ends {
                Some([start, _]) => start.energy(gibbs)?,
                None => {
                    sum_energy(step.reactants.iter().copied(), |index| {
                        super::run::species_energy(report.species(index)?, gibbs)
                    })? - level / KCAL_PER_HARTREE
                }
            };
            let reaction = reaction_at(index)?;
            let source_key = profile::source_key(doc, &reaction);
            let mut product = Some(state);
            for (leg, pair) in path.order.array_windows::<2>().enumerate() {
                let minimum = path.minima.get(pair[1])?;
                let to_state = if leg + 2 == path.order.len() {
                    product.take()?
                } else {
                    let mut intermediate = profile::state(
                        Kind::Intermediate,
                        minimum.label(doc, index, leg + 1),
                        (minimum.energy_hartree
                            + if gibbs {
                                minimum.gibbs_correction_hartree?
                            } else {
                                0.
                            }
                            - reference)
                            * KCAL_PER_HARTREE,
                    );
                    let geometry = thumbnails::profile_side(&[&minimum.frame]);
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
                    let mut state = profile::state(
                        Kind::TransitionState,
                        format!("TS{}.{}‡", index + 1, leg + 1),
                        height,
                    );
                    if let Some((geometry, view)) = saddle_geometry(result, &segment.frames) {
                        state.geometry =
                            side_geometry(plan, report, spectators.terms(), Some(geometry));
                        rotation.get_or_insert(view);
                    }
                    if !gibbs && let Some(irc) = irc::saved(result) {
                        samples = profile::irc_samples(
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
            |result| result.status == reshiki::qcdata::Status::Converged,
        );
        let unresolved = (value.transition_state_requested || value.ts.is_some()) && !verified;
        let barrier = if unresolved {
            None
        } else if gibbs {
            value.free_barrier
        } else {
            value.barrier.or_else(|| {
                let result = value.ts.as_ref()?;
                if result.status != reshiki::qcdata::Status::Converged {
                    return None;
                }
                let saddle = result.energy_hartree?;
                let reactant = sum_energy(step.reactants.iter().copied(), |index| {
                    super::run::species_energy(report.species(index)?, false)
                })?;
                Some((saddle - reactant) * KCAL_PER_HARTREE)
            })
        }
        .filter(|value| value.is_finite());
        let transition = barrier.map(|barrier| {
            let state = profile::state(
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
                && let (Some(path), Some(saddle), Some(barrier)) =
                    (irc::saved(result), result.energy_hartree, barrier)
            {
                samples =
                    profile::irc_samples(path, saddle - barrier / KCAL_PER_HARTREE, barrier, delta);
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
            source_key: (index > 0).then(|| profile::source_key(doc, &current)),
            irc: samples,
        });
        if plan.cycle.is_some() {
            cycle_steps.push(index);
        }
    }
    let method = report.steps.first()?.as_ref()?.method.label().into();
    let mut figure = EnergyProfile::new(
        plan.cycle.unwrap_or(first.arrow),
        profile::source_key(doc, &reaction),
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
            let energy = |index| super::run::species_energy(report.species(index)?, gibbs);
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
    let ([_, ts, _], view) = thumbnails::profile_geometry_from_frames(
        result,
        frame(ends.reactant)?,
        frame(result.frame)?,
        frame(ends.product)?,
    )?;
    Some((ts, view))
}

/// A single-arrow search uses its optimized endpoint complexes as the energy reference.
fn single_ends<'a>(
    plan: &Plan,
    report: &'a Report,
) -> Option<[&'a super::run::DiscoveredMinimum; 2]> {
    if plan.steps.len() != 1 {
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
    let mut reference = None;
    energy_levels(plan, report, |level, _| {
        let energy = sum_energy(level.terms(), |index| {
            super::run::species_energy(report.species(index)?, gibbs)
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

pub(super) fn overall(plan: &Plan, report: &Report, gibbs: bool) -> Option<f64> {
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

fn default_gibbs(
    plan: &Plan,
    report: &Report,
    options: &[super::run::StepOptions],
) -> Option<bool> {
    let mut active = options.iter().filter(|options| options.any()).peekable();
    let preferred = active.peek().is_some()
        && active.all(|options| !options.reaction_energy && !options.barrier);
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
        if count > reshiki::qcdata::MAX_CALC_ATOMS {
            return None;
        }
        frames.extend(std::iter::repeat_n(frame, term.coefficient as usize));
    }
    if frames.len() == 1 && saddle.is_some() {
        return saddle;
    }
    let mut geometry = thumbnails::profile_side(&frames)?;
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

impl super::State {
    /// Refresh each linked figure in the same edit that stores the calculation.
    pub(in crate::app::xtb) fn refresh_linked_profiles(
        &self,
        drawing: &Document,
        graphics: &mut [Graphic],
        unit: EnergyUnit,
    ) -> bool {
        let electronic = std::cell::OnceCell::new();
        let gibbs = std::cell::OnceCell::new();
        let mut reset = false;
        for figure in graphics
            .iter_mut()
            .filter_map(|g| g.energy_profile.as_deref_mut())
        {
            if !self.follows(drawing, figure) {
                continue;
            }
            let free = figure.energy_kind == EnergyProfileKind::Gibbs;
            let cache = if free { &gibbs } else { &electronic };
            let fresh = cache.get_or_init(|| {
                let mut profile = build(drawing, &self.plan, &self.work.report, free, unit)
                    .filter(|profile| profile.states.len() <= EnergyProfile::MAX_STATES)?;
                self.apply_live_zero(&mut profile);
                Some(profile)
            });
            if let Some(fresh) = fresh {
                reset |= figure.relink(fresh.clone());
            }
        }
        reset
    }

    fn apply_live_zero(&self, profile: &mut EnergyProfile) {
        if let Some(index) = self
            .work
            .reference_state
            .as_ref()
            .and_then(|choice| choice.resolve(profile))
        {
            profile.set_zero(index);
        }
    }
}

impl App {
    pub(super) fn xtb_path_profile_for(
        &self,
        source: PathSource,
        gibbs: bool,
    ) -> Option<EnergyProfile> {
        let state = source.state(&self.tab.xtb)?;
        if !self.xtb_path_current(source) {
            return None;
        }
        let cycle = match state.plan.cycle {
            Some(id) => Some(self.xtb_cycle_drawing(id)?),
            None => None,
        };
        let mut profile = build_from_drawing(
            cycle.as_deref().unwrap_or(&self.tab.doc),
            &state.plan,
            &state.work.report,
            gibbs,
            self.appearance.energy_unit,
        )?;
        state.apply_live_zero(&mut profile);
        Some(profile)
    }

    pub(super) fn xtb_set_path_zero(&mut self, source: PathSource, index: usize) {
        if source.state(&self.tab.xtb).is_none_or(super::State::busy) {
            return;
        }
        let Some(choice) = self.xtb_path_profile(source).and_then(|mut profile| {
            profile
                .set_zero(index)
                .then(|| super::run::ZeroChoice::new(&profile, index))
                .flatten()
        }) else {
            return;
        };
        let state = match source {
            PathSource::Single => &mut self.tab.xtb.single_path,
            PathSource::Scheme => &mut self.tab.xtb.scheme,
        };
        if let Some(state) = state {
            state.work.reference_state = Some(choice);
            state.work.reference_summary.get_mut().take();
        }
    }

    pub(in crate::app::xtb) fn xtb_path_profile(
        &self,
        source: PathSource,
    ) -> Option<EnergyProfile> {
        let state = source.state(&self.tab.xtb)?;
        let gibbs = default_gibbs(&state.plan, &state.work.report, &state.options)?;
        self.xtb_path_profile_for(source, gibbs)
    }

    pub(in crate::app) fn xtb_scheme_profile_available(&self) -> bool {
        self.xtb_scheme_current()
            && self.tab.xtb.scheme.as_ref().is_some_and(|state| {
                default_gibbs(&state.plan, &state.work.report, &state.options).is_some()
            })
    }

    /// Live detached results may include synthetic balancing atoms whose map
    /// cannot be attached to the drawing. Geometry and trace agreement are
    /// still checked by the ordinary playback binder before they are used.
    pub(in crate::app::xtb) fn xtb_scheme_profile_results(
        &self,
        figure: &EnergyProfile,
    ) -> Vec<Arc<CalcResult>> {
        [PathSource::Single, PathSource::Scheme]
            .into_iter()
            .filter_map(|source| {
                let state = source.state(&self.tab.xtb)?;
                (state.can_follow(figure)
                    && self.xtb_path_current(source)
                    && self
                        .xtb_profile_reactions(figure)
                        .is_some_and(|steps| state.follows_steps(&steps)))
                .then_some(state)
            })
            .flat_map(|state| &state.work.report.steps)
            .flatten()
            .flat_map(|value| {
                value.ts.iter().cloned().chain(
                    value.discovered.iter().flat_map(|path| {
                        path.segments.iter().map(|segment| Arc::clone(&segment.ts))
                    }),
                )
            })
            .collect()
    }

    pub(in crate::app::xtb::ts) fn xtb_select_single_path_profile(&mut self, id: u64) {
        let Some((index, graphic)) = self
            .tab
            .doc
            .graphics
            .iter()
            .enumerate()
            .find(|(_, g)| g.id == id)
        else {
            return;
        };
        let fresh = graphic.energy_profile.as_deref().and_then(|profile| {
            let path = self.tab.xtb.single_path.as_ref()?;
            if !path.follows(&self.tab.doc, profile) {
                return None;
            }
            self.xtb_path_profile_for(
                PathSource::Single,
                profile.energy_kind == EnergyProfileKind::Gibbs,
            )
            .filter(|fresh| fresh.states.len() <= EnergyProfile::MAX_STATES)
        });
        if let Some(fresh) = fresh {
            self.xtb_relink_and_select_profile(index, fresh);
        } else {
            self.select_energy_profile(id);
        }
    }

    fn xtb_relink_and_select_profile(&mut self, index: usize, fresh: EnergyProfile) {
        let Some(graphic) = self.tab.doc.graphics.get(index) else {
            return;
        };
        let id = graphic.id;
        let Some(placed) = graphic.energy_profile.as_deref() else {
            return;
        };
        let mut updated = placed.clone();
        let reset = updated.relink(fresh);
        if updated != *placed {
            let before = self.tab.doc.clone();
            let Some(graphic) = self.tab.doc.graphics.get_mut(index) else {
                return;
            };
            graphic.energy_profile = Some(Box::new(updated));
            self.error = false;
            self.changed(before);
            if self.error {
                return;
            }
        }
        self.select_energy_profile(id);
        if reset {
            self.note_profile_zero_reset();
        }
    }

    pub(in crate::app) fn xtb_place_path_profile(&mut self, source: PathSource) {
        if self.tab.busy || self.tab.drawing_edit_active() {
            return;
        }
        let Some(fresh) = self.xtb_path_profile(source) else {
            self.status = "Complete the scheme energies to place a profile".into();
            self.error = false;
            return;
        };
        if fresh.states.len() > EnergyProfile::MAX_STATES {
            self.status = format!(
                "A placed energy profile fits up to {} states",
                EnergyProfile::MAX_STATES
            );
            self.error = true;
            return;
        }
        let Some(state) = source.state(&self.tab.xtb) else {
            return;
        };
        if let Some(index) = self.tab.doc.graphics.iter().position(|g| {
            g.energy_profile.as_deref().is_some_and(|profile| {
                profile.energy_kind == fresh.energy_kind && state.follows(&self.tab.doc, profile)
            })
        }) {
            self.xtb_relink_and_select_profile(index, fresh);
            return;
        }
        let ids: Vec<_> = if let Some(cycle) = state.plan.cycle {
            vec![cycle]
        } else {
            state
                .plan
                .arrows
                .iter()
                .filter_map(|arrow| preview(&self.tab.doc, *arrow).ok())
                .flat_map(|reaction| reaction.ids())
                .collect()
        };
        let (width, height) = fresh.natural_size(&self.tab.doc.drawing_style);
        let size = Point::new(width, height);
        let Some(origin) = profile::profile_origin_for_ids(&self.tab.doc, &ids, size) else {
            return;
        };
        let before = self.tab.doc.clone();
        let id = self.tab.doc.next_id();
        let style = GraphicStyle {
            width_pt: self.tab.doc.drawing_style.line_width_pt,
            ..Default::default()
        };
        self.tab
            .doc
            .graphics
            .push(Graphic::energy_profile(id, origin, size, fresh, style));
        self.error = false;
        self.changed(before);
        if !self.error {
            self.select_energy_profile(id);
            self.status = "Placed the energy profile · ⌘Z removes it".into();
        }
    }

    /// Call once after a run completes. Authored position, style, model layout,
    /// view rotation, and detached figures retain the single-step behavior.
    pub(in crate::app) fn xtb_refresh_scheme_profile(&mut self, before: Document) {
        let reset = self.xtb_scheme_current()
            && self.tab.xtb.scheme.as_ref().is_some_and(|state| {
                state.refresh_linked_profiles(
                    &before,
                    &mut self.tab.doc.graphics,
                    self.appearance.energy_unit,
                )
            });
        if self.tab.doc != before {
            let status = self.status.clone();
            self.error = false;
            self.changed(before);
            if !self.error {
                self.status = status;
                if reset {
                    self.note_profile_zero_reset();
                }
            }
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
