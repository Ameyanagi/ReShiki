//! Desktop path profile placement, selection and undo.
use super::{
    PathSource,
    plan::{Plan, preview},
    run::Report,
};
use crate::app::{App, xtb::ts::profile};
use reshiki::document::{Document, Point};
use reshiki::graphics::{EnergyProfile, EnergyProfileKind, EnergyUnit, Graphic, GraphicStyle};
use reshiki::qcdata::CalcResult;
use reshiki::reaction_profile::path::{
    build, build_from_drawing, default_gibbs as default_path_gibbs,
};
use std::sync::Arc;

pub(super) use reshiki::reaction_profile::path::overall;

fn default_gibbs(
    plan: &Plan,
    report: &Report,
    options: &[super::run::StepOptions],
) -> Option<bool> {
    let mut active = options.iter().filter(|options| options.any()).peekable();
    let preferred = active.peek().is_some()
        && active.all(|options| !options.reaction_energy && !options.barrier);
    default_path_gibbs(plan, report, preferred)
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
            self.xtb_finish_energy_profile_placement(id);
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
