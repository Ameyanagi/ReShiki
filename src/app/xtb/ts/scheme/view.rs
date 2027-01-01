//! A single setup sheet and the multistep reaction's progress and Path result.
use super::run::{StepOptions, StepStatus, StepValue, minimum_label};
use super::{Action, BARRIER_SKIPPED, PathSource, Quantity, State};
use crate::app::energy_plot::profile::{Marker, Profile, Sample, Side, Style, relaxation_stroke};
use crate::app::help::{Placement, modal, no_modal};
use crate::app::models3d::thumbnail::Thumbnail;
use crate::app::workspace::{accessible_command, named_checkbox};
use crate::app::xtb::level::{self, Level};
use crate::app::xtb::tone::{Tone, line};
use crate::app::xtb::{self, EnergyUnit};
use crate::app::{App, Message};
use iced::widget::{Space, canvas, column, container, progress_bar, row, text};
use iced::{Element, Length, Rectangle, Renderer, Theme, mouse};
use reshiki::graphics::{EnergyProfile, EnergyProfileSample, EnergyProfileStateKind};

const CYCLE_SESSION_NOTE: &str =
    "Step details are available during this session. Calculate again after reopening to see them.";

fn quantities(options: &StepOptions) -> [(Quantity, &'static str, &'static str, bool); 4] {
    [
        (
            Quantity::Energy,
            "energy",
            "Reaction energy ΔE",
            options.reaction_energy,
        ),
        (Quantity::Barrier, "barrier", "Barrier ΔE‡", options.barrier),
        (
            Quantity::FreeEnergy,
            "free-energy",
            "Free energy ΔG",
            options.free_energy,
        ),
        (
            Quantity::FreeBarrier,
            "free-barrier",
            "Free barrier ΔG‡",
            options.free_barrier,
        ),
    ]
}

fn any_quantity(options: &[StepOptions]) -> bool {
    options.iter().any(|options| options.any())
}

fn step_shape(step: &super::plan::Step) -> (u64, u64) {
    let count = |terms: &[super::plan::Term]| {
        terms
            .iter()
            .map(|term| u64::from(term.coefficient))
            .sum::<u64>()
    };
    (count(&step.reactants), count(&step.products))
}

fn drawn_two_reactants(step: &super::plan::Step) -> bool {
    let reactants = step.drawn_side(false);
    reactants.len() == 2 && reactants.iter().all(|term| term.coefficient == 1)
}

fn tick(
    index: usize,
    id: &str,
    label: &'static str,
    checked: bool,
    message: Option<Message>,
) -> Element<'static, Message> {
    named_checkbox(
        format!("xtb-scheme-{index}-{id}"),
        format!("Step {} · {label}", index + 1),
        label,
        checked,
        message,
    )
    .into()
}

fn completed(state: &State) -> usize {
    state
        .work
        .steps
        .iter()
        .filter(|status| matches!(status, StepStatus::Done))
        .count()
}

fn result_level(state: &State) -> Level {
    state
        .work
        .report
        .steps
        .iter()
        .flatten()
        .next()
        .map_or(state.level, |value| value.level)
}

fn global_error(state: &State) -> Option<&str> {
    state.work.error.as_deref().filter(|error| {
        !state
            .work
            .report
            .steps
            .iter()
            .flatten()
            .any(|value| value.error.as_deref() == Some(*error))
    })
}

fn status_line(status: &StepStatus) -> (&str, Tone) {
    match status {
        StepStatus::Pending => ("Waiting", Tone::Muted),
        StepStatus::Running => ("Calculating…", Tone::Warning),
        StepStatus::Done => ("Done", Tone::Good),
        StepStatus::Failed(reason) => (reason, Tone::Error),
        StepStatus::Cancelled => ("Canceled · finished results kept", Tone::Muted),
        StepStatus::Skipped => ("Not selected", Tone::Muted),
    }
}

fn energy_rows(value: &StepValue, unit: EnergyUnit) -> Vec<(String, String)> {
    [
        ("ΔE", value.energy),
        ("ΔE‡ from step reactants", value.barrier),
        ("ΔG (298 K)", value.gibbs),
        ("ΔG‡ from step reactants (298 K)", value.free_barrier),
    ]
    .into_iter()
    .filter_map(|(name, value)| {
        value
            .filter(|value| value.is_finite())
            .map(|value| (name.into(), signed_energy(unit, value)))
    })
    .collect()
}

fn signed_energy(unit: EnergyUnit, value: f64) -> String {
    let formatted = unit.format(value);
    if value > 0. && unit.number(value) != unit.number(0.) {
        format!("+{formatted}")
    } else {
        formatted
    }
}

/// Use the same complete starting and final inventories as the plotted levels.
fn overall(state: &State, free: bool) -> Option<f64> {
    super::profile::overall(&state.plan, &state.work.report, free)
}

impl App {
    pub(super) fn xtb_reference_barriers(&self, source: PathSource, state: &State) -> Vec<String> {
        if state.plan.reference.is_none() && state.work.reference_state.is_none()
            || state
                .work
                .reference_state
                .as_ref()
                .is_some_and(|choice| choice.kind == EnergyProfileStateKind::TransitionState)
        {
            return Vec::new();
        }
        let key = super::run::SummaryKey {
            file: (self.tab.file_epoch, self.tab.revision),
            unit: self.appearance.energy_unit,
            cyclic: state.plan.cyclic,
        };
        if let Some((_, summary)) = state
            .work
            .reference_summary
            .borrow()
            .as_ref()
            .filter(|(cached, _)| *cached == key)
        {
            return summary.clone();
        }
        let result: Vec<_> = [false, true]
            .into_iter()
            .filter_map(|gibbs| {
                use super::plan::RestingState;
                let figure = self.xtb_path_profile_for(source, gibbs)?;
                let reference = figure.reference.as_ref()?;
                let reference_position = reference
                    .state
                    .or_else(|| match state.plan.reference {
                        Some(RestingState::Level(level)) => {
                            state.work.report.plotted_level(&figure, level)
                        }
                        _ => None,
                    })
                    .unwrap_or(0);
                let origin = if reference.state.is_none() {
                    "the resting state"
                } else {
                    &reference.label
                };
                let turnover =
                    figure.states.last()?.energy_kcal - figure.states.first()?.energy_kcal;
                let values: Vec<_> = figure
                    .states
                    .iter()
                    .enumerate()
                    .filter(|(_, point)| point.kind == EnergyProfileStateKind::TransitionState)
                    .filter_map(|(index, point)| {
                        let wraps = index < reference_position;
                        if wraps && !key.cyclic {
                            return None;
                        }
                        let relative = point.energy_kcal + if wraps { turnover } else { 0. };
                        let next = if wraps { " (next turnover)" } else { "" };
                        Some(format!(
                            "{} {}{next}",
                            point.label,
                            key.unit.format(relative)
                        ))
                    })
                    .collect();
                let quantity = match (key.cyclic, gibbs) {
                    (true, false) => "Transition-state ΔE",
                    (true, true) => "Transition-state ΔG",
                    (false, false) => "ΔE‡",
                    (false, true) => "ΔG‡",
                };
                (!values.is_empty())
                    .then(|| format!("{quantity} from {origin} · {}", values.join(" · ")))
            })
            .collect();
        *state.work.reference_summary.borrow_mut() = Some((key, result.clone()));
        result
    }

    pub(in crate::app) fn with_scheme_sheet<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some(state) = self.tab.xtb.scheme.as_ref().filter(|state| state.sheet) else {
            return no_modal(base);
        };
        let current = self.xtb_scheme_current();
        let idle = !self.xtb_running() && !self.tab.busy;
        let mlip_model = self.appearance.mlip.active_model(None);
        let title = if state.plan.cycle.is_some() {
            "Calculate catalytic cycle"
        } else {
            "Calculate scheme"
        };
        let mut content = column![
            text(format!("{title} · {} steps", state.plan.steps.len())).size(21),
            line(format!("{} unique species · shared species are calculated once", state.plan.species.len()), Tone::Muted),
            line("Free energies use frequencies at 298.15 K. For a barrier, review the atom map when prompted.", Tone::Muted),
        ].spacing(10);
        if state.endpoint_warning {
            content = content.push(line(super::super::review::ENDPOINT_WARNING, Tone::Warning));
        }
        if state.plan.cycle.is_some() && state.work.steps.is_empty() {
            content = content.push(line(CYCLE_SESSION_NOTE, Tone::Muted));
        }
        for (index, (options, reaction)) in state.options.iter().zip(&state.plan.steps).enumerate()
        {
            let [energy, barrier, free_energy, free_barrier] =
                quantities(options).map(|(quantity, id, label, checked)| {
                    tick(
                        index,
                        id,
                        label,
                        checked,
                        idle.then(|| Action::Toggle(index, quantity).into()),
                    )
                });
            let mut step = column![
                text(format!(
                    "Step {} · {}",
                    index + 1,
                    super::plan::step_label(&state.plan, index)
                ))
                .size(13),
                row![energy, barrier].spacing(18).wrap().vertical_spacing(5),
                row![free_energy, free_barrier]
                    .spacing(18)
                    .wrap()
                    .vertical_spacing(5),
            ]
            .spacing(7);
            for note in &reaction.notes {
                step = step.push(line(note, Tone::Warning));
            }
            if options.transition_state() && step_shape(reaction) == (2, 2) {
                let (note, tone) = if drawn_two_reactants(reaction) {
                    (
                        "Starts from an encounter complex of the two reactants; barrier is referenced to separated reactants.",
                        Tone::Muted,
                    )
                } else {
                    (
                        "An encounter complex requires both reactants to be drawn separately in this step.",
                        Tone::Warning,
                    )
                };
                step = step.push(line(note, tone));
            }
            content = content.push(
                container(step)
                    .padding(10)
                    .width(Length::Fill)
                    .style(crate::app::workspace::panel),
            );
        }
        if !current {
            content = content.push(line(
                "The scheme changed. Close this sheet and select it again.",
                Tone::Error,
            ));
        }
        if !any_quantity(&state.options) {
            content = content.push(line(
                "Choose at least one quantity to calculate.",
                Tone::Muted,
            ));
        }
        if let Some(reason) = xtb::unavailable() {
            content = content.push(line(reason, Tone::Muted));
        }
        let level = self.xtb_level();
        content = content.push(level::block(
            level,
            level::Use::Scheme,
            idle,
            Some(self.mlip_level_summary()),
        ));
        if level.method == reshiki::qcdata::XtbMethod::Mlip && mlip_model.is_none() {
            content = content.push(level::mlip_missing_notice("xtb-scheme-open-mlip-settings"));
        }
        let run = if state.endpoint_warning {
            "Continue".into()
        } else {
            level.button(title)
        };
        content = content.push(crate::app::widgets::dialog_actions(
            [],
            accessible_command("xtb-scheme-cancel-setup", "Cancel scheme setup", "Cancel")
                .on_press(Action::Close.into()),
            accessible_command("xtb-scheme-calculate", run.clone(), run)
                .style(crate::appearance::primary)
                .on_press_maybe(
                    (idle
                        && current
                        && xtb::available()
                        && any_quantity(&state.options)
                        && level::Use::Scheme.refusal(level.method).is_none()
                        && (level.method != reshiki::qcdata::XtbMethod::Mlip
                            || mlip_model.is_some()))
                    .then(|| Action::Run.into()),
                ),
        ));
        modal(
            base,
            crate::app::widgets::padded_scrollable(content).into(),
            720.,
            700.,
            Placement::Fit,
            Action::Close.into(),
        )
    }

    /// The selected scheme gets one card; its setup is always a separate sheet.
    pub(in crate::app::xtb) fn xtb_scheme_card(&self) -> Element<'_, Message> {
        let state = self
            .tab
            .xtb
            .scheme
            .as_ref()
            .filter(|_| self.xtb_scheme_selected());
        let cycle = self.selected_cycle().is_some();
        let setup_error = self.xtb_cycle_setup_error();
        let mut content = column![
            text(state.map_or_else(
                || {
                    if cycle {
                        "Catalytic cycle"
                    } else {
                        "Reaction scheme"
                    }
                    .to_owned()
                },
                |s| super::plan::title(&s.plan)
            ))
            .size(14)
        ]
        .spacing(8);
        if let Some(reason) = setup_error {
            content = content.push(line(reason, Tone::Error));
        }
        if let Some(state) = state {
            content = content.push(line(
                format!(
                    "{} steps{} · {} unique species · {}",
                    state.plan.steps.len(),
                    if state.plan.cyclic { " in a cycle" } else { "" },
                    state.plan.species.len(),
                    result_level(state).label()
                ),
                Tone::Muted,
            ));
            if state.busy() {
                content = content.push(self.xtb_scheme_progress(state, true));
            } else {
                if state
                    .plan
                    .steps
                    .iter()
                    .any(|step| super::plan::skipped_barrier(step).is_some())
                {
                    content = content.push(line(state.completion_summary(), Tone::Warning));
                }
                for (name, value) in [
                    ("Overall ΔE", overall(state, false)),
                    ("Overall ΔG", overall(state, true)),
                ] {
                    if let Some(value) = value {
                        content = content.push(
                            text(format!(
                                "{name} {}",
                                signed_energy(self.appearance.energy_unit, value)
                            ))
                            .size(13),
                        );
                    }
                }
                let failed = state
                    .work
                    .steps
                    .iter()
                    .filter(|status| matches!(status, StepStatus::Failed(_)))
                    .count();
                if failed != 0 {
                    content = content.push(line(
                        format!(
                            "{failed} {} attention · finished results kept",
                            if failed == 1 {
                                "step needs"
                            } else {
                                "steps need"
                            }
                        ),
                        Tone::Warning,
                    ));
                }
                if let Some(error) = global_error(state) {
                    content = content.push(line(error, Tone::Error));
                }
                for barrier in self.xtb_reference_barriers(PathSource::Scheme, state) {
                    content = content.push(line(barrier, Tone::Muted));
                }
            }
        } else if setup_error.is_none() {
            let note = if cycle {
                CYCLE_SESSION_NOTE
            } else {
                "Calculate the selected steps together. Shared species are calculated once."
            };
            content = content.push(line(note, Tone::Muted));
        }
        content = content.push(
            accessible_command(
                "xtb-scheme-setup",
                if cycle {
                    "Choose quantities for the catalytic cycle"
                } else {
                    "Choose quantities for the reaction scheme"
                },
                if cycle {
                    "Calculate cycle…"
                } else {
                    "Calculate scheme…"
                },
            )
            .on_press_maybe(self.xtb_scheme_open_action()),
        );
        if let Some(state) = state {
            if state.busy() {
                content = content.push(
                    accessible_command(
                        "xtb-scheme-cancel",
                        "Cancel the scheme and keep finished results",
                        "Cancel (keep finished)",
                    )
                    .on_press(Action::Cancel.into()),
                );
            } else if self.xtb_scheme_current() && self.xtb_scheme_profile_available() {
                content = content.push(
                    self.xtb_scheme_place_button("xtb-scheme-place-card", PathSource::Scheme),
                );
            }
        }
        crate::app::inspector::card(container(content).padding(10).width(Length::Fill))
    }

    pub(in crate::app::xtb) fn xtb_scheme_palette_visible(&self) -> bool {
        self.tab.xtb.palette.open && self.xtb_scheme_result_selected()
    }

    fn xtb_scheme_progress<'a>(&'a self, state: &'a State, details: bool) -> Element<'a, Message> {
        let count = completed(state);
        let total = state.plan.steps.len();
        let mut content = column![
            line(
                format!("Calculating scheme · {count} of {total} steps done"),
                Tone::Muted
            ),
            progress_bar(0.0..=total.max(1) as f32, count as f32).girth(5),
        ]
        .spacing(6);
        if let Some(reviews) = &state.reviews {
            content = content.push(line(
                reviews.active.map_or_else(
                    || "Preparing atom-map reviews…".into(),
                    |index| format!("Reviewing the atom map · step {} of {total}", index + 1),
                ),
                Tone::Warning,
            ));
        }
        if let Some(progress) = &state.work.progress {
            content = content.push(line(
                format!(
                    "{} of {} species done · {}",
                    progress.completed_species, progress.total_species, progress.label
                ),
                Tone::Muted,
            ));
        }
        if let Some(error) = global_error(state) {
            content = content.push(line(error, Tone::Error));
        }
        if details {
            if let Some(progress) = &state.work.progress {
                for (index, species) in state.plan.species.iter().enumerate() {
                    let used =
                        state
                            .plan
                            .steps
                            .iter()
                            .zip(&state.options)
                            .any(|(step, options)| {
                                options.any()
                                    && step
                                        .reactants
                                        .iter()
                                        .chain(&step.products)
                                        .any(|term| term.species == index)
                            });
                    if !used && super::plan::detached_reference(&state.plan) != Some(index) {
                        continue;
                    }
                    let status = if progress.species == Some(index) {
                        "Calculating…"
                    } else if state.work.report.species(index).is_some() {
                        "Done"
                    } else {
                        "—"
                    };
                    content = content.push(
                        row![
                            text(&species.label).size(12).width(Length::Fill),
                            line(status, Tone::Muted)
                        ]
                        .spacing(8),
                    );
                }
            }
            for index in 0..total {
                let (status, tone) =
                    state
                        .work
                        .steps
                        .get(index)
                        .map(status_line)
                        .unwrap_or_else(|| {
                            if state
                                .reviews
                                .as_ref()
                                .is_some_and(|reviews| reviews.active == Some(index))
                            {
                                ("Reviewing atom map…", Tone::Warning)
                            } else {
                                ("Waiting", Tone::Muted)
                            }
                        });
                content = content.push(
                    column![
                        text(format!(
                            "Step {} · {}",
                            index + 1,
                            super::plan::step_label(&state.plan, index)
                        ))
                        .size(12),
                        line(status, tone),
                    ]
                    .spacing(2),
                );
            }
        }
        content.into()
    }

    fn xtb_scheme_place_button(
        &self,
        id: &'static str,
        source: PathSource,
    ) -> Element<'_, Message> {
        crate::app::widgets::place_button(
            id,
            "Place the scheme energy profile in the drawing",
            "Place energy profile",
        )
        .on_press(Action::Place(source).into())
        .into()
    }

    pub(in crate::app::xtb) fn xtb_discovered_path(
        &self,
        source: PathSource,
        inspector: bool,
    ) -> Element<'_, Message> {
        let Some(state) = source.state(&self.tab.xtb) else {
            return Space::new().into();
        };
        let unit = self.appearance.energy_unit;
        let current = self.xtb_path_current(source);
        let profile = self.xtb_path_profile(source);
        let has_profile = profile.is_some();
        let mut content = column![line(
            format!(
                "{} · {} unique species",
                result_level(state).label(),
                state.plan.species.len()
            ),
            Tone::Muted
        )]
        .spacing(8);
        if !current {
            content = content.push(line(
                if state.plan.cycle.is_some() {
                    "The catalytic cycle changed. These energies refer to the earlier drawing."
                } else {
                    "The scheme changed. These energies refer to the earlier drawing."
                },
                Tone::Warning,
            ));
        }
        if state.busy() {
            content = content.push(self.xtb_scheme_progress(state, false));
        }
        if let Some(profile) = profile {
            let controls = (!state.busy()).then(|| {
                super::super::profile::zero_controls(&profile, "xtb-path", |index| {
                    Action::SetZero(source, index).into()
                })
            });
            if !state.busy() && state.plan.reference.is_some() && profile.reference.is_none() {
                content = content.push(line(
                    "The resting-state energy is unavailable. The profile uses the first reactants as zero.",
                    Tone::Warning,
                ));
            }
            let chart = SchemeChart::new(profile, &self.tab.doc, !current);
            let accessible = chart.accessible_name();
            content = content.push(reshiki::accessibility::image(
                "xtb-scheme-profile",
                accessible,
                canvas(chart)
                    .width(Length::Fill)
                    .height(if inspector { 290. } else { 260. }),
            ));
            if let Some(controls) = controls {
                content = content.push(controls);
                for barrier in self.xtb_reference_barriers(source, state) {
                    content = content.push(line(barrier, Tone::Muted));
                }
            }
        }
        for index in 0..state.plan.steps.len() {
            let mut step = column![
                text(format!(
                    "Step {} · {}",
                    index + 1,
                    super::plan::step_label(&state.plan, index)
                ))
                .size(12)
            ]
            .spacing(3);
            if let Some(reaction) = state.plan.steps.get(index) {
                for note in reaction
                    .notes
                    .iter()
                    .filter(|note| note.starts_with(BARRIER_SKIPPED))
                {
                    step = step.push(line(note, Tone::Warning));
                }
            }
            if let Some(value) = state.work.step(index) {
                for (name, value) in energy_rows(value, unit) {
                    step = step.push(
                        row![
                            text(name).size(12).width(Length::Fill),
                            text(value).size(12)
                        ]
                        .spacing(8),
                    );
                }
                if state
                    .plan
                    .steps
                    .get(index)
                    .is_some_and(|reaction| step_shape(reaction) == (2, 2))
                    && (value.barrier.is_some() || value.free_barrier.is_some())
                {
                    step = step.push(line(
                        "Encounter-complex search · barrier from separated reactants",
                        Tone::Muted,
                    ));
                }
                #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                if let Some(result) = &value.ts
                    && let Some(controls) =
                        self.xtb_walsh_controls(result, format!("xtb-step-{index}-orbitals"))
                {
                    step = step.push(controls);
                }
                if let Some(path) = &value.discovered {
                    let label = |node: usize| {
                        let position = path.order.iter().position(|id| *id == node)?;
                        Some(if position == 0 {
                            "Reactant".to_owned()
                        } else if position + 1 == path.order.len() {
                            "Product".to_owned()
                        } else {
                            minimum_label(path.minima.get(node)?, &self.tab.doc, index, position)
                        })
                    };
                    for pair in path.order.array_windows::<2>() {
                        let (Some(from), Some(to)) = (label(pair[0]), label(pair[1])) else {
                            continue;
                        };
                        if let Some(segment) = path
                            .segments
                            .iter()
                            .find(|s| [s.reactant, s.product] == *pair)
                            && let Some(saddle) = segment.ts.energy_hartree
                            && let Some(minimum) = path.minima.get(pair[0])
                        {
                            let reference = |free| {
                                if state.plan.steps.len() > 1
                                    && Some(&pair[0]) == path.order.first()
                                {
                                    let reactants = &state.plan.steps.get(index)?.reactants;
                                    super::plan::sum_energy(reactants.iter().copied(), |id| {
                                        super::run::species_energy(
                                            state.work.report.species(id)?,
                                            free,
                                        )
                                    })
                                } else if free {
                                    Some(minimum.energy_hartree + minimum.gibbs_correction_hartree?)
                                } else {
                                    Some(minimum.energy_hartree)
                                }
                            };
                            let mut detail = format!("{from} → {to} · IRC verified");
                            if let Some(origin) = reference(false) {
                                let barrier = (saddle - origin) * reshiki::qcdata::KCAL_PER_HARTREE;
                                detail.push_str(&format!(
                                    " · ΔE‡ from {from} {}",
                                    unit.format(barrier)
                                ));
                            }
                            if let Some(origin) = reference(true)
                                && let Some(thermo) = &segment.ts.thermo
                            {
                                let barrier = (saddle + thermo.gibbs_correction_hartree - origin)
                                    * reshiki::qcdata::KCAL_PER_HARTREE;
                                detail.push_str(&format!(
                                    " · ΔG‡ from {from} {}",
                                    unit.format(barrier)
                                ));
                            }
                            step = step.push(line(detail, Tone::Good));
                            #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
                            if let Some(controls) = self.xtb_walsh_controls(
                                &segment.ts,
                                format!("xtb-segment-{index}-{}-orbitals", segment.reactant),
                            ) {
                                step = step.push(controls);
                            }
                        }
                    }
                    for gap in &path.gaps {
                        if let (Some(from), Some(to)) = (label(gap.reactant), label(gap.product)) {
                            step = step.push(line(
                                format!("{from} → {to} · unresolved · {}", gap.reason),
                                Tone::Warning,
                            ));
                        }
                    }
                    for note in &path.diagnostics {
                        step = step.push(line(note, Tone::Muted));
                    }
                    if !path.has_gibbs()
                        && state
                            .options
                            .get(index)
                            .is_some_and(|option| option.free_barrier || option.free_energy)
                    {
                        step = step.push(line("The expanded path shows electronic energies. Gibbs corrections are incomplete.", Tone::Muted));
                    }
                }
                if let Some(error) = &value.error {
                    step = step.push(line(error, Tone::Error));
                }
            }
            if let Some(status) = state.work.steps.get(index) {
                let (label, tone) = status_line(status);
                if !matches!(status, StepStatus::Done)
                    && !state
                        .work
                        .step(index)
                        .is_some_and(|value| value.error.as_deref() == Some(label))
                {
                    step = step.push(line(label, tone));
                }
                if matches!(status, StepStatus::Failed(_) | StepStatus::Cancelled) {
                    step = step.push(
                        accessible_command(
                            format!("xtb-scheme-retry-{index}"),
                            format!("Retry step {}", index + 1),
                            "Retry",
                        )
                        .on_press_maybe(
                            (!self.xtb_running() && current && xtb::available())
                                .then(|| Action::Retry(index).into()),
                        ),
                    );
                }
            }
            content = content.push(
                container(step)
                    .padding(8)
                    .width(Length::Fill)
                    .style(crate::app::workspace::panel),
            );
        }
        for (name, value) in [
            ("Overall ΔE", overall(state, false)),
            ("Overall ΔG (298 K)", overall(state, true)),
        ] {
            if let Some(value) = value {
                content = content.push(
                    row![
                        text(name).size(13).width(Length::Fill),
                        text(signed_energy(unit, value)).size(13)
                    ]
                    .spacing(8),
                );
            }
        }
        for note in &state.plan.notes {
            content = content.push(line(note, Tone::Muted));
        }
        if !state.busy()
            && let Some(error) = global_error(state)
        {
            content = content.push(line(error, Tone::Error));
        }
        if state.busy() {
            content = content.push(
                accessible_command(
                    "xtb-scheme-path-cancel",
                    "Cancel the scheme and keep finished results",
                    "Cancel (keep finished)",
                )
                .on_press(Action::Cancel.into()),
            );
        } else if current {
            if has_profile {
                content = content.push(self.xtb_scheme_place_button("xtb-scheme-place", source));
            }
            if super::drawing::available(&state.work.report) {
                content = content.push(
                    crate::app::widgets::place_button(
                        "xtb-scheme-place-discovered",
                        "Place a separate editable drawing of the discovered reaction steps",
                        "Place discovered scheme",
                    )
                    .on_press(Action::PlaceDiscovered(source).into()),
                );
            }
        }
        content.into()
    }
}

/// The same labelled axes, level layout and molecular renderer as the TS Path.
struct SchemeChart {
    profile: Profile,
    energy_kind: &'static str,
    thumbnails: Vec<Thumbnail>,
    untraced_steps: Vec<Vec<Sample>>,
    irc_joins: Vec<[Sample; 2]>,
    traced: bool,
}

impl SchemeChart {
    fn new(energy: EnergyProfile, doc: &reshiki::document::Document, stale: bool) -> Self {
        let coordinates = profile_coordinates(&energy);
        let mut thumbnails = vec![];
        let StepTraces {
            samples,
            untraced_steps,
            irc_joins,
        } = step_traces(&energy, &coordinates);
        let traced = !samples.is_empty();
        let samples = if traced {
            samples
        } else {
            let mut stationary: Vec<_> = energy
                .states
                .iter()
                .zip(&coordinates)
                .map(|(state, &x)| Sample {
                    x,
                    energy: state.energy_kcal,
                })
                .collect();
            stationary.sort_by(|a, b| a.x.total_cmp(&b.x));
            stationary
        };
        let markers = energy
            .states
            .iter()
            .zip(coordinates)
            .map(|(state, x)| {
                let transition = state.kind == EnergyProfileStateKind::TransitionState;
                let thumbnail = state.geometry.as_ref().and_then(|geometry| {
                    let image = Thumbnail::new(
                        &geometry.frame,
                        &geometry.bonds,
                        &geometry.forming,
                        &geometry.breaking,
                        energy.rotation,
                    )?
                    .in_document(doc);
                    let index = thumbnails.len();
                    thumbnails.push(image);
                    Some(index)
                });
                Marker {
                    sample: Sample {
                        x,
                        energy: state.energy_kcal,
                    },
                    label: state.label.clone(),
                    side: if transition { Side::Above } else { Side::Below },
                    transition,
                    note: None,
                    connector_from: None,
                    tooltip: None,
                    thumbnail,
                }
            })
            .collect();
        Self {
            profile: Profile {
                samples,
                overlay: vec![],
                markers,
                selected: None,
                style: if traced { Style::Line } else { Style::Levels },
                unit: energy.unit,
                x_title: "Reaction coordinate".into(),
                x_ticks: false,
                highlight_curve: false,
                stale,
            },
            energy_kind: energy.energy_kind.label(),
            thumbnails,
            untraced_steps,
            irc_joins,
            traced,
        }
    }

    fn accessible_name(&self) -> String {
        format!(
            "Scheme energy profile · {} ({}) · {}",
            self.energy_kind,
            self.profile.unit.label(),
            self.profile
                .markers
                .iter()
                .map(|marker| format!(
                    "{} {}",
                    marker.label,
                    self.profile.unit.number(marker.sample.energy)
                ))
                .collect::<Vec<_>>()
                .join(" · ")
        )
    }
}

#[derive(Default)]
struct StepTraces {
    samples: Vec<Sample>,
    untraced_steps: Vec<Vec<Sample>>,
    irc_joins: Vec<[Sample; 2]>,
}

/// Draw saved IRC samples as a curve, with dotted joins to separated minima.
/// An untraced step has a dashed guide between its stationary states.
fn step_traces(profile: &EnergyProfile, coordinates: &[f64]) -> StepTraces {
    let stationary = |index: usize| {
        Some(Sample {
            x: *coordinates.get(index)?,
            energy: profile.states.get(index)?.energy_kcal,
        })
    };
    let mut traces = StepTraces::default();
    for (index, step) in profile.steps.iter().enumerate() {
        if step.unresolved {
            continue;
        }
        let [start, end] = profile.separated_irc_ends(step);
        let plot_sample = |sample: &EnergyProfileSample| Sample {
            x: index as f64 + sample.x,
            energy: sample.energy_kcal,
        };
        let trace: Vec<_> = step
            .irc
            .iter()
            .filter(|sample| sample.x.is_finite() && sample.energy_kcal.is_finite())
            .filter(|sample| {
                start.is_none_or(|start| sample.x >= start.x)
                    && end.is_none_or(|end| sample.x <= end.x)
            })
            .map(plot_sample)
            .collect();
        if trace.len() >= 2 {
            if !traces.samples.is_empty() {
                traces.samples.push(Sample {
                    x: f64::NAN,
                    energy: f64::NAN,
                });
            }
            traces.samples.extend(trace);
            for (sample, state) in [(start, step.from), (end, step.to)] {
                if let Some(sample) = sample
                    && let Some(minimum) = stationary(state)
                {
                    traces.irc_joins.push([plot_sample(&sample), minimum]);
                }
            }
        } else {
            traces.untraced_steps.push(
                std::iter::once(step.from)
                    .chain(step.transition)
                    .chain(std::iter::once(step.to))
                    .filter_map(stationary)
                    .collect(),
            );
        }
    }
    traces
}

fn profile_coordinates(profile: &EnergyProfile) -> Vec<f64> {
    let mut coordinates = vec![0.; profile.states.len()];
    for (index, step) in profile.steps.iter().enumerate() {
        if let Some(x) = coordinates.get_mut(step.from) {
            *x = index as f64;
        }
        if let Some(x) = coordinates.get_mut(step.to) {
            *x = index as f64 + 1.;
        }
        if let Some(x) = step
            .transition
            .and_then(|transition| coordinates.get_mut(transition))
        {
            *x = index as f64 + 0.5;
        }
    }
    coordinates
}

impl canvas::Program<Message> for SchemeChart {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let layout = self.profile.layout(bounds);
        self.profile
            .draw_energy(&mut frame, theme, &layout, self.energy_kind);
        let ink = if self.profile.stale {
            crate::appearance::muted(theme)
        } else {
            theme.palette().text
        };
        for step in &self.untraced_steps {
            let guide = canvas::Path::new(|path| {
                for (index, &sample) in step.iter().enumerate() {
                    let point = layout.point(sample);
                    if index == 0 {
                        path.move_to(point);
                    } else {
                        path.line_to(point);
                    }
                }
            });
            frame.stroke(
                &guide,
                canvas::Stroke {
                    line_dash: canvas::LineDash {
                        segments: &[3., 3.],
                        offset: 0,
                    },
                    ..canvas::Stroke::default().with_color(ink).with_width(0.8)
                },
            );
        }
        let muted = crate::appearance::muted(theme);
        for &[end, minimum] in &self.irc_joins {
            frame.stroke(
                &canvas::Path::line(layout.point(end), layout.point(minimum)),
                relaxation_stroke(muted),
            );
        }
        if self.traced {
            let half =
                (layout.plot.width / self.profile.markers.len().max(1) as f32 * 0.3).min(22.);
            for marker in &self.profile.markers {
                let at = layout.point(marker.sample);
                frame.stroke(
                    &canvas::Path::line(
                        iced::Point::new(at.x - half, at.y),
                        iced::Point::new(at.x + half, at.y),
                    ),
                    canvas::Stroke::default().with_color(ink).with_width(2.),
                );
            }
        }
        for model in &layout.models {
            if let Some(thumbnail) = self.thumbnails.get(model.thumbnail) {
                thumbnail.draw(
                    &mut frame,
                    model.bounds.center(),
                    model.bounds.size(),
                    theme,
                );
            }
        }
        self.profile
            .draw_hover(&mut frame, theme, &layout, cursor.position_in(bounds));
        vec![frame.into_geometry()]
    }
}

#[cfg(test)]
mod tests;
