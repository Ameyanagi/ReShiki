//! The drawing's calculation level: one method and solvent for every run,
//! chosen beside each Calculate button and saved with the file.
use super::Action;
use super::state::{METHODS, SOLVENTS};
use super::tone::{Tone, line};
use crate::app::{App, Message};
use iced::widget::{column, container, responsive, row, text};
use iced::{Alignment, Element, Length};
use reshiki::qcdata::XtbMethod;

pub(crate) use reshiki::xtb_data::Level;
use reshiki_xtb_jobs::method::supports_solvent;

/// Below this width the molecule line stacks Method over Solvent, so neither
/// menu clips its choice ("GFN2-xTB", "ML potential", "Gas phase").
const LINE_ROW_MIN_WIDTH: f32 = 280.;
/// The captions' column when the line stacks, so both menus start together.
const CAPTION_WIDTH: f32 = 44.;

/// What a Calculate button runs, for the methods that cannot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Use {
    Energy,
    Barrier,
    Scan,
    Scheme,
}

impl Use {
    /// Why `method` cannot do this, in a few words.
    pub(crate) fn refusal(self, method: XtbMethod) -> Option<&'static str> {
        match (self, method) {
            (Self::Barrier, XtbMethod::GfnFf) => Some("no transition-state search"),
            (Self::Scheme, XtbMethod::GfnFf) => Some("schemes run GFN2-xTB, g-xTB or ML potential"),
            (Self::Scan, XtbMethod::GfnFf) => Some("no orbitals"),
            (Self::Scan, XtbMethod::GXtb | XtbMethod::Mlip) => Some("this scan runs GFN2-xTB only"),
            _ => None,
        }
    }
}

impl App {
    /// This drawing's level; a drawing without one uses the default for new
    /// drawings, the Calculate card's own settings.
    pub(crate) fn xtb_level(&self) -> Level {
        self.tab.doc.calc_level.as_ref().map_or(
            Level {
                method: self.xtb.settings.method,
                solvent: self.xtb.settings.solvent,
            },
            Level::from_doc,
        )
    }

    /// The card's settings with this drawing's level.
    pub(crate) fn xtb_card_settings(&self) -> super::Settings {
        let level = self.xtb_level();
        super::Settings {
            method: level.method,
            solvent: level.solvent,
            ..self.xtb.settings.clone()
        }
    }

    /// Like the canvas theme, the level is saved with this drawing only and
    /// is no Undo step; the default for new drawings stays as it was.
    pub(crate) fn xtb_set_level(&mut self, level: Level) {
        self.tab.doc.calc_level = Some(level.to_doc());
    }

    /// Summary of the default ML potential for reaction/scheme Level blocks.
    pub(crate) fn mlip_level_summary(&self) -> String {
        match self.appearance.mlip.active_model(None) {
            Some(m) => {
                let dom = if m.charge_spin_aware {
                    "charge & spin aware"
                } else {
                    "neutral closed-shell only"
                };
                #[cfg(not(target_arch = "wasm32"))]
                let ep =
                    if self.appearance.mlip.electronic_properties && reshiki_xtb_worker::INCLUDED {
                        format!(
                            "+ {} orbitals",
                            self.appearance.mlip.electronic_method.label()
                        )
                    } else {
                        "ML only".into()
                    };
                #[cfg(target_arch = "wasm32")]
                let ep = String::from("ML only");
                format!("{} ★ · {dom} · gas phase · {ep}", m.name)
            }
            None => "Not set up · Settings → Calculations".into(),
        }
    }
}

pub(crate) fn solvent_name(solvent: Option<&'static str>) -> String {
    match solvent {
        None => "Gas phase".into(),
        Some(name) if name.chars().all(|c| c.is_ascii_uppercase()) => name.into(),
        Some(name) => {
            let mut chars = name.chars();
            chars
                .next()
                .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        }
    }
}

/// A solvent in the pick list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Solvent(Option<&'static str>);

impl std::fmt::Display for Solvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&solvent_name(self.0))
    }
}

/// A sheet's [`molecule_line`], with what the chosen method is for, or why
/// it cannot do `task`. Reaction runs use each method's default SCF
/// settings. `idle` is false while a calculation runs.
pub(crate) fn block<'a>(
    level: Level,
    task: Use,
    idle: bool,
    mlip_summary: Option<String>,
) -> Element<'a, Message> {
    let note = match (task.refusal(level.method), level.method) {
        (Some(refusal), method) => Some((format!("{}: {refusal}", method.label()), Tone::Warning)),
        (None, XtbMethod::GXtb) => Some(("More accurate, slower".into(), Tone::Muted)),
        (None, XtbMethod::GfnFf) => Some(("Fast, geometry only".into(), Tone::Muted)),
        (None, XtbMethod::Mlip) => Some((
            mlip_summary.unwrap_or_else(|| "Gas phase · Settings → Calculations".into()),
            Tone::Muted,
        )),
        (None, XtbMethod::Gfn2Xtb) => None,
    };
    molecule_line(level, None, note, idle)
}

/// Settings → Calculations, where ML potentials are downloaded and chosen.
pub(crate) fn mlip_settings_button<'a>(
    id: &'static str,
) -> reshiki::accessibility::Button<'a, Message> {
    crate::app::workspace::accessible_command(
        id,
        "Set up ML potential in Settings",
        "Set up ML potential…",
    )
    .on_press(Message::Settings(crate::app::settings_page::Action::Open(
        Some(crate::app::settings_page::Section::Calculations),
    )))
}

/// The warning for the ML potential method with no model installed, beside
/// [`mlip_settings_button`] with the accessibility `id`.
pub(crate) fn mlip_missing_notice<'a>(id: &'static str) -> Element<'a, Message> {
    row![
        line("No ML potential installed", Tone::Warning),
        mlip_settings_button(id),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .wrap()
    .vertical_spacing(4)
    .into()
}

/// The solvent menu, or the fixed medium while a run goes or for GFN-FF.
fn solvent<'a>(level: Level, idle: bool, width: Length) -> Element<'a, Message> {
    if !supports_solvent(level.method) {
        return line(
            format!("Gas phase ({} has no solvent)", level.method.label()),
            Tone::Muted,
        );
    }
    if !idle {
        return line(solvent_name(level.solvent), Tone::Muted);
    }
    // Solvent alone: the drawing keeps its saved method, even where the
    // line shows a method a conformer minimizer fixes.
    let choose = |s: Solvent| Message::Xtb(Action::Solvent(s.0));
    let options: Vec<_> = std::iter::once(Solvent(None))
        .chain(SOLVENTS.map(|name| Solvent(Some(name))))
        .collect();
    reshiki::accessibility::select(
        "xtb-level-solvent",
        "Solvent",
        options.clone(),
        Solvent(level.solvent).to_string(),
        choose,
        crate::appearance::pick_list(options, Some(Solvent(level.solvent)), choose)
            .text_size(12)
            .width(width),
    )
    .into()
}

/// A method in the single-molecule menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Method(XtbMethod);

impl std::fmt::Display for Method {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.label())
    }
}

/// The Level and Solvent menus, in Setup above the pinned Run. `locked`
/// explains a fixed method and `note` what it is for or why it cannot run;
/// both sit right under the Level menu.
/// Method and Solvent share one row when there is room, and stack in a narrow
/// inspector so each keeps its full name.
pub(super) fn molecule_line<'a>(
    level: Level,
    locked: Option<String>,
    note: Option<(String, Tone)>,
    idle: bool,
) -> Element<'a, Message> {
    let fixed = locked.is_some();
    let notes = (locked.map(|reason| (reason, Tone::Muted)).into_iter())
        .chain(note)
        .collect::<Vec<_>>();
    responsive(move |size| {
        let notes = || {
            (!notes.is_empty()).then(|| {
                column(notes.iter().map(|(note, tone)| line(note.clone(), *tone))).spacing(2)
            })
        };
        let method: Element<'a, Message> = if idle && !fixed {
            let choose = |m: Method| Message::Xtb(Action::Method(m.0));
            reshiki::accessibility::select(
                "xtb-level-method",
                "Method",
                METHODS.map(Method).to_vec(),
                level.method.label(),
                choose,
                crate::appearance::pick_list(
                    METHODS.map(Method).to_vec(),
                    Some(Method(level.method)),
                    choose,
                )
                .text_size(12)
                .width(Length::Fill),
            )
            .into()
        } else {
            line(level.method.label(), Tone::Muted)
        };
        let solvent_view = if supports_solvent(level.method) {
            solvent(level, idle, Length::Fill)
        } else {
            line("Gas phase", Tone::Muted)
        };
        if size.width >= LINE_ROW_MIN_WIDTH {
            column![
                row![
                    text("Level").size(12),
                    container(method).width(Length::FillPortion(3)),
                    container(solvent_view).width(Length::FillPortion(2)),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
            ]
            .push(notes())
            .spacing(4)
            .into()
        } else {
            let caption = |name| text(name).size(12).width(CAPTION_WIDTH);
            column![row![caption("Level"), method].align_y(Alignment::Center)]
                .push(notes().map(|notes| row![caption(""), notes]))
                .push(row![caption("Solvent"), solvent_view].align_y(Alignment::Center))
                .spacing(4)
                .into()
        }
    })
    .height(Length::Shrink)
    .into()
}

#[cfg(test)]
mod tests;
