//! The Predict tab's NMR · Calculations switch, and Calculations' Setup or
//! Results: one at a time, with Run pinned below Setup.
use super::level::{Level, molecule_line};
use super::state::{self, Settings};
use super::tone::{Tone, line};
use super::{Action, CalcTask, Outcome, Page, browser};
use crate::app::inspector::Section;
use crate::app::widgets::{Fit, Segment, back_link, segmented, track};
use crate::app::workspace::{accessible_checkbox, accessible_command, control, hover_hint};
use crate::app::{App, InspectorTab, Message};
use crate::appearance::MlipLocalModel;
use iced::widget::{canvas, column, container, progress_bar, row, text, tooltip};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Theme, mouse};
use reshiki::models3d::Model3d;
use reshiki::qcdata::XtbMethod;

const WIDE: Length = Length::Fill;

/// A field caption shared by the Calculations cards.
pub(super) fn label<'a>(content: &'a str) -> Element<'a, Message> {
    text(content).size(12).into()
}

/// The molecule Setup, resolved once for its card, its Run footer and the
/// Results bar's Run current setup.
pub(super) struct Setup<'a> {
    /// The card's settings at the drawing's level; a search's xTB
    /// minimizer sets the method.
    settings: Settings,
    /// The minimizer, not the level, chose the method.
    fixed_method: bool,
    target: Option<Vec<u64>>,
    first: Option<u64>,
    model: Option<&'a Model3d>,
    numbers: Option<Vec<u8>>,
    /// The drawn (charge, unpaired electrons), and whether typed values apply.
    drawn: (i32, u32),
    typed: bool,
    /// The (charge, unpaired electrons) a run uses.
    state: (i32, u32),
    /// The ML potential that runs, when the method is ML potential.
    mlip: Option<&'a MlipLocalModel>,
    /// Why Run cannot start.
    pub(super) blocked: Option<String>,
}

/// Why this build cannot run `method`.
fn engine_missing(method: XtbMethod) -> Option<&'static str> {
    #[cfg(not(target_arch = "wasm32"))]
    let included = match method {
        XtbMethod::Mlip => reshiki_xtb_worker::MLIP_INCLUDED,
        _ => reshiki_xtb_worker::INCLUDED,
    };
    #[cfg(target_arch = "wasm32")]
    let included = super::can_calculate();
    (!included).then_some(match method {
        XtbMethod::Mlip => "ML potential engine is not included in this build",
        _ => "xTB engine is not included in this build",
    })
}

/// The pinned footer below a Setup: Run with ⌘R, and why it cannot run.
pub(super) fn run_footer<'a>(
    id: &'static str,
    name: String,
    label: String,
    run: Option<Message>,
    blocked: Option<String>,
) -> Element<'a, Message> {
    let keys = super::rerun_keys();
    column![
        row![
            hover_hint(
                reshiki::accessibility::button(id, name, text(label).size(12))
                    .padding([7, 18])
                    .style(crate::appearance::primary)
                    .on_press_maybe(run.filter(|_| blocked.is_none())),
                format!("Run ({keys})"),
                tooltip::Position::Top,
            ),
            line(keys, Tone::Muted),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    ]
    .push(blocked.map(|reason| {
        reshiki::accessibility::status(
            format!("{id}-blocked"),
            reason.clone(),
            line(reason, Tone::Muted),
        )
    }))
    .spacing(4)
    .into()
}

impl App {
    pub(in crate::app) fn xtb_reaction_card_shows_live_search(&self) -> bool {
        !self.xtb_scheme_selection()
            && !self.xtb_scheme_selected()
            && self
                .xtb_live_ts()
                .is_some_and(|live| self.xtb_reaction_card_arrow() == Some(live.request.arrow))
    }

    /// Predict: the NMR · xTB switch above its page.
    #[cfg(test)]
    pub(in crate::app) fn predict_inspector(&self) -> Element<'_, Message> {
        self.predict_inspector_parts().0
    }

    /// The Predict page and its transport or Run controls for the
    /// inspector to pin below its scroll area.
    pub(in crate::app) fn predict_inspector_parts(
        &self,
    ) -> (Element<'_, Message>, Option<Element<'_, Message>>) {
        let page = self.xtb.page;
        let switch = segmented(
            [
                (Page::Nmr, "NMR", "nmr"),
                (Page::Xtb, "Calculations", "xtb"),
            ]
            .map(|(choice, name, id)| {
                Segment::new(
                    format!("predict-page-{id}"),
                    name,
                    page == choice,
                    Some(Message::Xtb(Action::Page(choice))),
                )
            }),
            Fit::Fill,
        );
        let content = column![switch].spacing(12);
        if page == Page::Nmr {
            return (content.push(self.nmr_inspector()).into(), None);
        }
        // Results or Setup, never both: Run stays pinned below Setup only.
        if self.xtb_results_mode()
            && let Some((palette, transport)) = self.xtb_inspector_palette_parts()
        {
            let recovery = self
                .xtb_selected_reaction()
                .and_then(|arrow| self.xtb_reaction_recovery(arrow));
            return (
                content
                    .push(self.xtb_results_bar())
                    .push(recovery)
                    .push(palette)
                    .into(),
                transport,
            );
        }
        let (setup, footer) = if self.xtb_scheme_selection() || self.xtb_scheme_selected() {
            (self.xtb_scheme_card(), None)
        } else {
            match self.xtb_selected_reaction() {
                Some(arrow) => self.xtb_reaction_parts(arrow),
                None => {
                    let setup = self.xtb_setup();
                    (self.xtb_card(&setup), self.xtb_run_footer(setup))
                }
            }
        };
        let back = self.xtb_results_available().then(|| {
            back_link("xtb-show-results", "Back to results")
                .on_press(Message::Xtb(Action::Setup(false)))
        });
        (content.push(back).push(setup).into(), footer)
    }

    /// Whether Calculations shows Results alone, Setup hidden until Edit setup.
    pub(in crate::app) fn xtb_results_mode(&self) -> bool {
        self.xtb.dock.inspector && !self.xtb_editing_setup() && self.xtb_results_to_show()
    }

    /// Whether the inspector dock has a result, failure or path to show.
    /// A molecule run's or scheme's progress, a cycle's setup error and a
    /// search the dock does not follow show in Setup instead.
    pub(in crate::app::xtb) fn xtb_results_to_show(&self) -> bool {
        #[cfg(all(not(target_arch = "wasm32"), feature = "xtb"))]
        let scanning = self.tab.xtb.scan.is_some();
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "xtb")))]
        let scanning = false;
        self.tab.xtb.palette.open
            && self.xtb_cycle_setup_error().is_none()
            && !self.xtb_scheme_running()
            && !self
                .tab
                .xtb
                .run
                .as_ref()
                .is_some_and(|run| run.ts.is_none())
            && !(self.xtb_reaction_card_shows_live_search()
                && !self.xtb_live_path_controls_visible())
            && (scanning || self.xtb_palette_visible() || self.xtb_palette_has_failure())
    }

    pub(super) fn xtb_setup_key(&self) -> super::SetupKey {
        (self.xtb_key(), self.xtb_selected_reaction())
    }

    /// Edit setup holds while its target stays selected.
    pub(super) fn xtb_editing_setup(&self) -> bool {
        self.tab.xtb.editing_setup == Some(self.xtb_setup_key())
    }

    /// Whether Setup offers Back to results.
    fn xtb_results_available(&self) -> bool {
        (self.xtb.dock.inspector && self.xtb_editing_setup() && self.xtb_results_to_show())
            || self.xtb_can_show()
    }

    /// Repeating a result uses its recorded settings, independently of the
    /// card and the current selection's fixed atoms.
    fn xtb_results_bar(&self) -> Element<'_, Message> {
        let mut actions = row![
            accessible_command("xtb-edit-setup", "Edit the calculation setup", "Edit setup")
                .on_press(Message::Xtb(Action::Setup(true))),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        let scheme = self.xtb_scheme_selection() || self.xtb_scheme_selected();
        let reaction = self.xtb_selected_reaction();
        let idle = !self.xtb_running()
            && self.xtb_drawing_idle()
            && !self.tab.xtb.energy_state.in_progress();
        if !scheme
            && reaction.is_none()
            && self.xtb_failed().is_none()
            && let Some(shown) = self.xtb_shown()
            && !shown.stale
            && shown.repeatable()
            && !super::conformers::is_search(&shown.stored.result)
            && let reshiki::qcdata::Settings::Xtb(settings) = &shown.stored.result.settings
            && engine_missing(settings.method).is_none()
        {
            actions = actions.push(
                accessible_command(
                    "xtb-repeat-result",
                    "Repeat this result with its saved settings on the current geometry",
                    "Repeat this result",
                )
                .on_press_maybe(idle.then(|| super::palette::Action::Recalculate.into())),
            );
        }
        let mut blocked = None;
        if !scheme {
            let ready = match reaction {
                Some(arrow) => self.xtb_can_calculate_reaction(arrow),
                None => {
                    blocked = self.xtb_setup().blocked;
                    idle && blocked.is_none()
                }
            };
            let hint = format!("Run current setup ({})", super::rerun_keys());
            actions = actions.push(hover_hint(
                accessible_command("xtb-rerun", hint.clone(), "Run current setup").on_press_maybe(
                    ready.then_some(Message::Xtb(Action::Entry(super::Entry::Rerun))),
                ),
                hint,
                tooltip::Position::Top,
            ));
        }
        column![actions.wrap().vertical_spacing(6)]
            .push(blocked.map(|reason| {
                let reason = format!("Current setup · {reason}");
                reshiki::accessibility::status(
                    "xtb-rerun-blocked",
                    reason.clone(),
                    line(reason, Tone::Muted),
                )
            }))
            .spacing(4)
            .into()
    }

    /// The molecule Setup, resolved once.
    pub(super) fn xtb_setup(&self) -> Setup<'_> {
        let card = self.xtb_card_settings();
        let settings = super::conformers::effective(&card, &self.xtb.conformers);
        let fixed_method = settings.method != card.method
            || (settings.task == CalcTask::Conformers
                && self.xtb.conformers.fixed_method().is_some());
        let target = self.xtb_target().filter(|atoms| !atoms.is_empty());
        let first = target.as_ref().and_then(|atoms| atoms.first().copied());
        let model = self.xtb_card_model(first);
        let numbers = model.and_then(|model| model_numbers(&self.tab.doc, model));
        let (drawn, typed, _) = self.xtb_card_charge(first);
        let mlip = (settings.method == XtbMethod::Mlip)
            .then(|| {
                self.appearance
                    .mlip
                    .active_model(settings.mlip_model.as_deref())
            })
            .flatten();
        let count = numbers
            .as_ref()
            .map_or(target.as_ref().map_or(0, Vec::len), Vec::len);
        let limit = browser::limit(settings.task);
        let state = match typed {
            true => settings.state(drawn).unwrap_or(drawn),
            false => drawn,
        };
        let blocked = if first.is_none() {
            Some(self.xtb_selection_hint().1)
        } else if let Some(reason) = browser::refusal(settings.task, settings.method) {
            Some(reason.into())
        } else if count > limit {
            Some(if settings.task.frequencies() {
                format!("Frequencies are limited to {limit} atoms; this molecule has {count}.")
            } else {
                format!("Too many atoms: {count}. The limit is {limit} atoms.")
            })
        } else if let Some(reason) = engine_missing(settings.method) {
            Some(reason.into())
        } else if settings.method == XtbMethod::Mlip && mlip.is_none() {
            Some("Choose an installed ML potential".into())
        } else if let Some(reason) =
            mlip.and_then(|m| m.state_error(state, settings.mlip_model.is_some()))
        {
            Some(reason)
        } else if settings.task == CalcTask::Conformers {
            self.xtb.conformers.config().err()
        } else {
            None
        }
        .or_else(|| check_electrons(&settings, drawn, typed, numbers.as_deref()).err());
        Setup {
            settings,
            fixed_method,
            target,
            first,
            model,
            numbers,
            drawn,
            typed,
            state,
            mlip,
            blocked,
        }
    }

    fn xtb_card(&self, setup: &Setup<'_>) -> Element<'_, Message> {
        if !super::can_calculate()
            && let Some(reason) = super::unavailable()
        {
            // Stored results stay readable in builds that cannot calculate.
            return reshiki::accessibility::status(
                "xtb-run-blocked",
                reason,
                container(text(reason).size(12)).padding(10).width(WIDE),
            );
        }
        let idle = self.tab.xtb.run.is_none();
        let settings = &setup.settings;
        // Progress and outcomes come first, where they are seen without scrolling.
        let mut body = column![].spacing(10);
        if let Some(run) = &self.tab.xtb.run {
            body = body.push(progress(run));
        } else if let Some(outcome) = self.xtb_outcome() {
            body = body.push(outcome_view(self, outcome));
        }
        body = body
            .push(self.xtb_task_section(settings.task, idle))
            .push(self.xtb_level_section(setup, idle))
            .push(self.xtb_electronic_section(setup, idle))
            .push(self.xtb_geometry_section(setup))
            .push((settings.task == CalcTask::Optimize).then(|| self.xtb_hold_section(setup, idle)))
            .push((settings.task == CalcTask::Conformers).then(|| {
                self.xtb_conformer_fields(idle, setup.numbers.as_deref(), setup.target.as_deref())
            }))
            .push(self.xtb_advanced_section(idle, state::electronic(settings.method)));
        self.inspector_section(
            Section::Xtb,
            "Calculation",
            self.xtb_setup_subtitle(setup),
            true,
            body,
        )
    }

    /// "GFN2-xTB · C₂H₆O (9 atoms)", or before the 3D model, the drawn
    /// heavy atoms: hydrogens are only counted once the model adds them.
    pub(super) fn xtb_setup_subtitle(&self, setup: &Setup<'_>) -> String {
        let settings = &setup.settings;
        let method = state::unbroken(setup.mlip.map_or(settings.method.label(), |m| &m.name));
        match (&setup.target, &setup.numbers) {
            (None, _) => self.xtb_selection_hint().0,
            (Some(_), Some(numbers)) => format!(
                "{method} · {} ({} atoms)",
                state::display_formula(numbers),
                numbers.len()
            ),
            (Some(atoms), None) => {
                let heavy = atoms
                    .iter()
                    .filter(|&&id| self.tab.doc.atom(id).is_some_and(|a| a.element != "H"))
                    .count();
                format!(
                    "{method} · {heavy} heavy atom{}",
                    if heavy == 1 { "" } else { "s" }
                )
            }
        }
    }

    /// The tasks this build runs, in two rows.
    fn xtb_task_section(&self, task: CalcTask, idle: bool) -> Element<'_, Message> {
        let choices: Vec<_> = (CalcTask::ALL.into_iter())
            .filter(|&choice| browser::offers(choice))
            .collect();
        let tasks = track(
            column(choices.chunks(choices.len().div_ceil(2)).map(|tasks| {
                row(tasks.iter().map(|&choice| {
                    Segment::new(
                        format!("xtb-task-{}", choice.label().to_lowercase()),
                        choice.label(),
                        task == choice,
                        idle.then_some(Message::Xtb(Action::Task(choice))),
                    )
                    .view(Fit::Fill)
                }))
                .spacing(2)
                .into()
            }))
            .spacing(2),
            Fit::Fill,
        );
        column![label("Task"), tasks].spacing(6).into()
    }

    /// The drawing's Method and Solvent, once, with what the method is for;
    /// then the ML potential's model and options.
    fn xtb_level_section(&self, setup: &Setup<'_>, idle: bool) -> Element<'_, Message> {
        const MLIP_SETTINGS: &str = "xtb-open-mlip-settings";
        let settings = &setup.settings;
        let mlip = &self.appearance.mlip;
        let ready = mlip.ready_models();
        let star = |id: &str| {
            if mlip.default_model.as_deref() == Some(id) {
                " ★"
            } else {
                ""
            }
        };
        let solvent = settings.solvent.is_some()
            && reshiki_xtb_jobs::method::supports_solvent(settings.method);
        let purpose: Option<String> = match (settings.method, setup.mlip) {
            (XtbMethod::Mlip, Some(m)) => {
                Some(format!("{}{} · {}", m.name, star(&m.id), m.domain_label()))
            }
            // A drawing from the desktop: Run says why, and there is nothing to set up.
            (XtbMethod::Mlip, None) if cfg!(target_arch = "wasm32") => {
                Some("Choose another method to calculate here".into())
            }
            (XtbMethod::Mlip, None) if ready.is_empty() => None,
            (XtbMethod::Mlip, None) => Some("Selected model removed · pick another below".into()),
            (method, _) => Some(
                state::method_note(method, solvent)
                    .unwrap_or(match method {
                        XtbMethod::GXtb => "Closer to DFT energies",
                        _ => "Default · most molecules",
                    })
                    .into(),
            ),
        };
        let missing = purpose.is_none();
        let mut section = column![molecule_line(
            Level {
                method: settings.method,
                solvent: settings.solvent,
            },
            setup
                .fixed_method
                .then(|| format!("Set by the {} minimizer", settings.method.label())),
            purpose.map(|purpose| (purpose, Tone::Muted)),
            idle && !self.tab.busy,
        )]
        .spacing(6)
        .push(missing.then(|| super::level::mlip_missing_notice(MLIP_SETTINGS)));
        if settings.method != XtbMethod::Mlip || ready.is_empty() {
            return section.into();
        }
        // Even a single installed model needs an explicit choice for an OMat doublet.
        let confirm_omat = setup.state == (0, 1) && setup.mlip.is_some_and(MlipLocalModel::is_omat);
        if ready.len() >= 2 || setup.mlip.is_none() || confirm_omat {
            let active = if confirm_omat {
                settings.mlip_model.as_deref()
            } else {
                setup.mlip.map(|m| m.id.as_str())
            };
            section = section.push(
                row(ready.iter().map(|m| {
                    let chosen = active == Some(m.id.as_str());
                    reshiki::accessibility::button(
                        format!("xtb-mlip-pick-{}", m.id),
                        format!("Use {} for this calculation", m.name),
                        text(format!("{}{}", m.name, star(&m.id))).size(11),
                    )
                    .padding([4, 8])
                    .checked(chosen)
                    .style(control(chosen))
                    .on_press_maybe(
                        idle.then(|| Message::Xtb(Action::MlipModel(Some(m.id.clone())))),
                    )
                    .into()
                }))
                .spacing(4)
                .wrap(),
            );
        }
        // A charged or open-shell molecule needs a model that handles it.
        if setup.mlip.is_some()
            && !ready
                .iter()
                .any(|m| m.state_error(setup.state, true).is_none())
        {
            section = section.push(super::level::mlip_settings_button(MLIP_SETTINGS));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if setup.mlip.is_some() && reshiki_xtb_worker::INCLUDED {
            let on = mlip.electronic_properties;
            let hint = match (on, mlip.electronic_method) {
                (false, _) => "Off: ML potential only (shared with Settings)",
                (true, crate::appearance::MlipElectronicMethod::Gfn2Xtb) => {
                    "Single-point GFN2-xTB at the final geometry; energies stay ML (shared with Settings)"
                }
                (true, crate::appearance::MlipElectronicMethod::GXtb) => {
                    "Single-point g-xTB at the final geometry; energies stay ML (shared with Settings)"
                }
            };
            section = section.push(
                column![
                    accessible_checkbox(
                        "xtb-mlip-electronic",
                        "Orbitals, ESP and bond orders",
                        on,
                        idle.then_some(Message::Xtb(Action::MlipElectronic(!on))),
                    ),
                    line(hint, Tone::Muted),
                ]
                .spacing(2),
            );
        }
        section.into()
    }

    /// Charge and spin, prefilled from the drawing, with the live check.
    fn xtb_electronic_section(&self, setup: &Setup<'_>, idle: bool) -> Element<'_, Message> {
        let settings = &setup.settings;
        let typed = |id, name, value: &str, drawn: String, on| {
            let value = if setup.typed { value } else { "" };
            field(id, name, &drawn, value, idle.then_some(on)).push(line(
                if value.trim().is_empty() {
                    "from drawing"
                } else {
                    "typed"
                },
                Tone::Muted,
            ))
        };
        let check =
            match check_electrons(settings, setup.drawn, setup.typed, setup.numbers.as_deref()) {
                Ok(text) if setup.numbers.is_some() => line(text, Tone::Good),
                Ok(text) => line(text, Tone::Muted),
                Err(text) => line(text, Tone::Warning),
            };
        column![
            row![
                typed(
                    "xtb-charge",
                    "Charge",
                    &settings.charge,
                    setup.drawn.0.to_string(),
                    Action::Charge as fn(String) -> Action
                ),
                typed(
                    "xtb-unpaired",
                    "Unpaired electrons",
                    &settings.unpaired,
                    setup.drawn.1.to_string(),
                    Action::Unpaired
                ),
            ]
            .spacing(8)
            // A wrapped label keeps the fields on one line.
            .align_y(Alignment::End),
            check,
        ]
        .spacing(6)
        .into()
    }

    /// A run uses the current model or prepares coordinates from the drawing.
    fn xtb_geometry_section(&self, setup: &Setup<'_>) -> Element<'_, Message> {
        let stale = setup.first.is_some_and(|atom| {
            self.tab
                .doc
                .models
                .iter()
                .any(|m| m.linked_atoms.contains(&atom))
        });
        let geometry = if setup.model.is_some() {
            line("Current 3D model", Tone::Muted)
        } else if stale {
            line(
                "Run prepares a new starting geometry from the edited drawing.",
                Tone::Warning,
            )
        } else {
            line(
                "Run builds the starting geometry from the 2D drawing.",
                Tone::Muted,
            )
        };
        column![label("Starting geometry"), geometry]
            .spacing(6)
            .into()
    }

    /// Hold selected atoms fixed, for an optimization.
    fn xtb_hold_section(&self, setup: &Setup<'_>, idle: bool) -> Element<'_, Message> {
        let selected = setup.target.as_ref().map_or(0, |atoms| {
            atoms
                .iter()
                .filter(|id| self.tab.selected.contains(id))
                .count()
        });
        let hint = match selected {
            0 => "Select atoms to hold them fixed".to_owned(),
            1 => "1 atom selected".to_owned(),
            n => format!("{n} atoms selected"),
        };
        let hold = setup.settings.hold_fixed;
        column![
            accessible_checkbox(
                "xtb-hold-fixed",
                "Hold selected atoms fixed",
                hold,
                idle.then_some(Message::Xtb(Action::HoldFixed(!hold))),
            ),
            line(hint, Tone::Muted),
        ]
        .spacing(3)
        .into()
    }

    /// Run with this Setup, or Cancel while it runs: pinned below the
    /// inspector's scroll area, never while it shows Results.
    fn xtb_run_footer(&self, setup: Setup<'_>) -> Option<Element<'_, Message>> {
        if !super::can_calculate()
            || self.inspector_tab != InspectorTab::Predict
            || self.xtb.page != Page::Xtb
            || self.xtb_scheme_selection()
            || self.xtb_scheme_selected()
            || self.tube_bend_active()
            || self.xtb_results_mode()
        {
            return None;
        }
        if self
            .tab
            .xtb
            .run
            .as_ref()
            .is_some_and(|run| run.ts.is_none())
        {
            return Some(
                reshiki::accessibility::button(
                    "xtb-cancel",
                    "Cancel calculation",
                    text("Cancel").size(12),
                )
                .padding([7, 18])
                .style(crate::appearance::secondary)
                .on_press(Message::Xtb(Action::Cancel))
                .into(),
            );
        }
        let task = setup.settings.task;
        Some(run_footer(
            "xtb-run",
            format!("Run calculation: {}", task.label()),
            format!("Run · {}", task.label()),
            (!self.xtb_running() && !self.tab.busy).then_some(Message::Xtb(Action::Run)),
            setup.blocked,
        ))
    }

    fn xtb_card_model(&self, first: Option<u64>) -> Option<&Model3d> {
        first
            .and_then(|atom| self.xtb_model(atom))
            .and_then(|index| self.tab.doc.models.get(index))
    }

    /// The drawn (charge, unpaired electrons), whether the card's typed
    /// values belong to this molecule, and the note when a blank Unpaired
    /// follows the 3D model's electron parity, as a generated model does.
    pub(super) fn xtb_card_charge(&self, first: Option<u64>) -> ((i32, u32), bool, Option<String>) {
        let drawn = first.map_or((0, 0), |atom| {
            let (charge, multiplicity) = reshiki::science::model_state(&self.tab.doc, atom);
            (charge, multiplicity.saturating_sub(1))
        });
        let settings = &self.xtb.settings;
        let typed = first.is_some() && settings.molecule == self.xtb_key();
        #[cfg(feature = "xtb")]
        if !(typed && !settings.unpaired.trim().is_empty())
            && let Some(numbers) = self
                .xtb_card_model(first)
                .and_then(|model| model_numbers(&self.tab.doc, model))
        {
            let charge = match typed {
                true => settings.state(drawn).map_or(drawn.0, |(charge, _)| charge),
                false => drawn.0,
            };
            let unpaired =
                reshiki::calculation_model::refine::unpaired_electrons(&numbers, charge, drawn.1);
            if unpaired != drawn.1 {
                let note = reshiki::calculation_model::refine::spin_note(unpaired);
                return ((drawn.0, unpaired), typed, Some(note));
            }
        }
        (drawn, typed, None)
    }

    /// Advanced, inside Setup right above the fields it opens.
    fn xtb_advanced_section(&self, idle: bool, electronic: bool) -> Element<'_, Message> {
        let settings = &self.xtb.settings;
        let toggle =
            crate::app::workspace::disclosure("xtb-level-more", "Advanced", settings.advanced)
                .on_press(Message::Xtb(Action::Advanced));
        if !settings.advanced {
            return toggle.into();
        }
        let set = |action: Action| idle.then_some(Message::Xtb(action));
        let convergence = segmented(
            [(false, "Normal"), (true, "Tight")].map(|(tight, name)| {
                Segment::new(
                    format!("xtb-convergence-{}", name.to_lowercase()),
                    name,
                    settings.tight == tight,
                    set(Action::Tight(tight)),
                )
            }),
            Fit::Fill,
        );
        let auto = Settings::default().threads();
        let threads = if cfg!(target_arch = "wasm32") {
            line(
                "1 (calculations in the browser use one thread)",
                Tone::Muted,
            )
        } else {
            segmented(
                [
                    (0, format!("Auto ({auto})")),
                    (1, "1".into()),
                    (2, "2".into()),
                    (4, "4".into()),
                ]
                .map(|(count, name)| {
                    Segment::new(
                        format!("xtb-threads-{count}"),
                        name.clone(),
                        settings.threads == count,
                        set(Action::Threads(count)),
                    )
                    .name(format!("{name} threads"))
                }),
                Fit::Fill,
            )
        };
        // SCF fields: empty is the method's default, shown greyed.
        let scf_idle = idle && electronic;
        let default_kelvin = if self.xtb_level().method == XtbMethod::GXtb {
            "0"
        } else {
            "300"
        };
        let field = |id, name, default, value, on: fn(String) -> Action| {
            field(id, name, default, value, scf_idle.then_some(on))
        };
        let scf = row![
            field(
                "xtb-accuracy",
                "Accuracy",
                "1.0",
                &settings.accuracy,
                Action::Accuracy
            ),
            field(
                "xtb-temperature",
                "Electronic temp. (K)",
                default_kelvin,
                &settings.temperature,
                Action::Temperature
            ),
            field(
                "xtb-iterations",
                "Max SCF iterations",
                "250",
                &settings.iterations,
                Action::Iterations
            ),
        ]
        .spacing(8)
        .align_y(Alignment::End);
        let scf_note = if !electronic {
            Some(line("No SCF settings with GFN-FF.", Tone::Muted))
        } else {
            settings
                .scf()
                .err()
                .map(|reason| line(reason, Tone::Warning))
        };
        column![toggle, scf]
            .push(scf_note)
            .push(accessible_checkbox(
                "xtb-conventions",
                "xtb 6.8 compatible",
                settings.xtb68,
                set(Action::Xtb68(!settings.xtb68)),
            ))
            .push(line(
                "Numerical conventions of xtb 6.8 instead of axtb's; recorded with the result.",
                Tone::Muted,
            ))
            .push(label("Threads"))
            .push(threads)
            .push(label("Optimizer convergence"))
            .push(convergence)
            .spacing(6)
            .into()
    }
}

/// A captioned text field; Return runs. No `on` leaves it read-only.
fn field<'a>(
    id: &'static str,
    name: &'static str,
    placeholder: &str,
    value: &str,
    on: Option<fn(String) -> Action>,
) -> iced::widget::Column<'a, Message> {
    column![
        label(name),
        reshiki::accessibility::text_input(id, name, placeholder, value)
            .on_input_maybe(on.map(|on| move |value| Message::Xtb(on(value))))
            .on_submit_maybe(on.map(|_| Message::Xtb(Action::Run)))
            .size(12)
            .padding(6),
    ]
    .spacing(3)
    .width(WIDE)
}

fn check_electrons(
    settings: &Settings,
    drawn: (i32, u32),
    typed: bool,
    numbers: Option<&[u8]>,
) -> Result<String, String> {
    let config = settings.config(drawn, typed, vec![])?;
    let Some(numbers) = numbers else {
        return Ok("Electrons are checked once the 3D model is made".into());
    };
    let protons = numbers.iter().map(|&z| u32::from(z)).sum();
    state::electrons(protons, config.charge, config.unpaired)
}

/// The atomic numbers of a model's atoms then its added hydrogens, as a
/// calculation sends them.
pub(super) fn model_numbers(
    doc: &reshiki::document::Document,
    model: &reshiki::models3d::Model3d,
) -> Option<Vec<u8>> {
    let heavy = (0..model.atoms.len()).map(|index| {
        let symbol = match &model.generated {
            Some(generated) => generated.elements.get(index).map(String::as_str),
            None => doc
                .atom(model.atoms.get(index)?.id)
                .map(|a| a.element.as_str()),
        }?;
        let z = reshiki::editing::ELEMENTS
            .iter()
            .position(|e| *e == symbol)?;
        u8::try_from(z + 1).ok()
    });
    heavy
        .chain(model.hydrogens.iter().map(|_| Some(1)))
        .collect()
}

/// The progress: text, the |ΔE| curve and a thin bar. Cancel is pinned
/// below, in Run's place.
fn progress(run: &super::Run) -> Element<'_, Message> {
    let status = match (&run.launch, &run.search) {
        (None, _) if run.model_stage.is_some() => run.status(),
        (None, _) => "Making the 3D model first (MMFF94s)".into(),
        (Some(_), Some(live)) => live.line(run.seconds()),
        (Some(_), None) => run
            .progress
            .line_for(run.config.task, &run.engine_label, run.seconds()),
    };
    // The browser's worker reports no steps to draw.
    let optimizing = !cfg!(target_arch = "wasm32")
        && run.config.task.optimizes()
        && run.launch.is_some()
        && !run.progress.hessian;
    column![line(status, Tone::Muted)]
        .push(optimizing.then(|| {
            canvas(Spark {
                deltas: run.progress.deltas().map(f64::abs).collect(),
                threshold: if run.config.tight { 1e-6 } else { 5e-6 },
            })
            .width(170)
            .height(46)
        }))
        // Embedding has no count yet: the bar waits at the start.
        .push(
            run.search
                .as_ref()
                .filter(|_| run.launch.is_some())
                .map(|live| progress_bar(0.0..=1.0, live.fraction().unwrap_or(0.)).girth(3)),
        )
        .push(optimizing.then(|| {
            progress_bar(
                0.0..=reshiki_optimize_steps() as f32,
                run.progress.step() as f32,
            )
            .girth(3)
        }))
        .spacing(6)
        .into()
}

/// The optimizer's step limit, which the bar counts against.
fn reshiki_optimize_steps() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    return reshiki_optimize::Options::default().max_steps;
    #[cfg(target_arch = "wasm32")]
    500
}

/// The card's last outcome. A finished result defers to the results
/// palette while it shows; its notes stay here.
pub(super) fn outcome_view<'a>(app: &App, outcome: &'a Outcome) -> Element<'a, Message> {
    match outcome {
        Outcome::Done {
            line: summary,
            notes,
            ..
        } => {
            let mut lines = column![].spacing(4);
            if !app.xtb_palette_visible() {
                lines = lines.push(line(summary.clone(), Tone::Good));
            }
            for note in notes {
                lines = lines.push(line(note.clone(), Tone::Warning));
            }
            lines.into()
        }
        Outcome::Failed(failed) => line(failed.explain(app.xtb_can_retry(failed)).0, Tone::Error),
        Outcome::Review(review) => {
            let mut lines = column![].spacing(4);
            for reason in &review.reasons {
                lines = lines.push(text(reason.clone()).size(12));
            }
            lines = lines.push(line(
                "Nothing was applied. The 3D model still shows the structure from before the optimization.",
                Tone::Muted,
            ));
            lines = lines.push(line(review.pending.line.clone(), Tone::Muted));
            lines = lines.push(
                row![
                    reshiki::accessibility::button(
                        "xtb-apply-anyway",
                        "Apply anyway",
                        text("Apply anyway").size(12)
                    )
                    .padding([6, 12])
                    .style(crate::appearance::primary)
                    .on_press(Message::Xtb(Action::ApplyAnyway)),
                    accessible_command("xtb-discard", "Discard optimized geometry", "Discard")
                        .on_press(Message::Xtb(Action::Discard)),
                ]
                .spacing(8),
            );
            container(lines)
                .padding(10)
                .width(WIDE)
                .style(|theme: &Theme| {
                    let warning = theme.palette().warning;
                    container::Style {
                        background: Some(Color { a: 0.12, ..warning }.into()),
                        border: iced::Border {
                            color: warning,
                            width: 1.,
                            radius: 6.0.into(),
                        },
                        ..Default::default()
                    }
                })
                .into()
        }
    }
}

/// |ΔE| per step on a log scale, with the convergence threshold dashed.
struct Spark {
    deltas: Vec<f64>,
    threshold: f64,
}

impl Spark {
    const TOP: f64 = -1.;
    const BOTTOM: f64 = -8.;
}

impl canvas::Program<Message> for Spark {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        theme: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let (left, width, height) = (24f32, bounds.width - 26., bounds.height - 10.);
        let y = |log: f64| {
            let t = ((Self::TOP - log.clamp(Self::BOTTOM, Self::TOP)) / (Self::TOP - Self::BOTTOM))
                as f32;
            2. + t * height
        };
        let muted = crate::appearance::muted(theme);
        let accent = theme.palette().primary;
        frame.stroke(
            &canvas::Path::rectangle(Point::new(left, 2.), iced::Size::new(width, height)),
            canvas::Stroke::default()
                .with_color(Color { a: 0.4, ..muted })
                .with_width(1.),
        );
        let threshold = y(self.threshold.log10());
        frame.stroke(
            &canvas::Path::line(
                Point::new(left, threshold),
                Point::new(left + width, threshold),
            ),
            canvas::Stroke {
                line_dash: canvas::LineDash {
                    segments: &[3., 3.],
                    offset: 0,
                },
                ..canvas::Stroke::default().with_color(accent).with_width(1.)
            },
        );
        // Superscript minus.
        for (log, label) in [(Self::TOP, "10\u{207B}¹"), (Self::BOTTOM, "10\u{207B}⁸")] {
            frame.fill_text(canvas::Text {
                content: label.into(),
                position: Point::new(left - 3., y(log) - 5.),
                color: muted,
                size: 8.5.into(),
                align_x: iced::alignment::Horizontal::Right.into(),
                ..Default::default()
            });
        }
        if self.deltas.len() > 1 {
            let step = width / (self.deltas.len() - 1).max(1) as f32;
            let path = canvas::Path::new(|path| {
                for (index, delta) in self.deltas.iter().enumerate() {
                    let point = Point::new(left + index as f32 * step, y(delta.max(1e-12).log10()));
                    if index == 0 {
                        path.move_to(point);
                    } else {
                        path.line_to(point);
                    }
                }
            });
            frame.stroke(
                &path,
                canvas::Stroke::default()
                    .with_color(theme.palette().text)
                    .with_width(1.3),
            );
        }
        frame.fill_text(canvas::Text {
            content: "|ΔE| per step, log".into(),
            position: Point::new(left + width, height + 1.),
            color: muted,
            size: 8.5.into(),
            align_x: iced::alignment::Horizontal::Right.into(),
            ..Default::default()
        });
        vec![frame.into_geometry()]
    }
}
