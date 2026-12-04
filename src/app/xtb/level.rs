//! The drawing's calculation level: one method and solvent for every run,
//! chosen beside each Calculate button and saved with the file.
use super::Action;
use super::state::{METHODS, SOLVENTS};
use super::tone::{Tone, line};
use crate::app::workspace::{accessible_command, control, hover_hint};
use crate::app::{App, Message};
use iced::widget::{column, row, text, tooltip};
use iced::{Alignment, Element, Length};
use reshiki::qcdata::{self, XtbMethod};
use reshiki_xtb_jobs::method::supports_solvent;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Level {
    pub method: XtbMethod,
    /// One of [`SOLVENTS`]; `None` is the gas phase. GFN-FF ignores it.
    pub solvent: Option<&'static str>,
}

const METHOD_WIDTH: f32 = 84.;
const SOLVENT_WIDTH: f32 = 140.;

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
            (Self::Scheme, XtbMethod::GfnFf) => Some("schemes run GFN2-xTB or g-xTB"),
            (Self::Scan, XtbMethod::GfnFf) => Some("no orbitals"),
            (Self::Scan, XtbMethod::GXtb) => Some("this scan runs GFN2-xTB only"),
            _ => None,
        }
    }
}

impl Level {
    #[cfg(test)]
    pub(crate) const fn gas(method: XtbMethod) -> Self {
        Self {
            method,
            solvent: None,
        }
    }

    pub(crate) fn from_doc(level: &reshiki::science::Level) -> Self {
        Self {
            method: level.method,
            // The file was validated against the same list.
            solvent: level
                .solvent
                .as_deref()
                .and_then(|name| SOLVENTS.into_iter().find(|s| *s == name)),
        }
    }

    pub(crate) fn to_doc(self) -> reshiki::science::Level {
        reshiki::science::Level {
            method: self.method,
            solvent: self.solvent.map(str::to_owned),
        }
    }

    /// The level a run actually has: GFN-FF in the gas phase.
    pub(crate) fn effective(self) -> Self {
        Self {
            solvent: self.solvent(),
            ..self
        }
    }

    /// The solvent a run uses: none with GFN-FF.
    pub(crate) fn solvent(self) -> Option<&'static str> {
        self.solvent.filter(|_| supports_solvent(self.method))
    }

    /// Whether a stored result was calculated at this level.
    pub(crate) fn matches(self, settings: &qcdata::XtbSettings) -> bool {
        settings.method == self.method
            && match (&settings.solvent, self.solvent()) {
                (None, None) => true,
                // xtb names are stored in lower case: "dmso".
                (Some(s), Some(name)) => {
                    s.model == qcdata::SolventModel::Alpb
                        && s.state == Default::default()
                        && s.name.eq_ignore_ascii_case(name)
                }
                _ => false,
            }
    }

    /// The level a stored xTB result ran at, if the menus offer it.
    pub(crate) fn of(settings: &qcdata::XtbSettings) -> Self {
        Self {
            method: settings.method,
            solvent: settings.solvent.as_ref().and_then(|s| {
                SOLVENTS
                    .into_iter()
                    .find(|name| name.eq_ignore_ascii_case(&s.name))
            }),
        }
    }

    /// "g-xTB · water"; the gas phase goes unsaid.
    pub(crate) fn label(self) -> String {
        match self.solvent() {
            Some(solvent) => format!("{} · {solvent}", self.method.label()),
            None => self.method.label().into(),
        }
    }

    /// "Calculate reaction energy · g-xTB · water".
    pub(crate) fn button(self, action: &str) -> String {
        format!("{action} · {}", self.label())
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

/// Method buttons and the solvent menu, for a sheet above its Calculate
/// button. Reaction runs use each method's default SCF settings, so the
/// sheets have no More settings. `idle` is false while a calculation runs.
pub(crate) fn block<'a>(level: Level, task: Use, idle: bool) -> Element<'a, Message> {
    let set = |level: Level| idle.then_some(Message::Xtb(Action::Level(level)));
    let methods = row(METHODS.map(|method| {
        let refusal = task.refusal(method);
        let active = level.method == method;
        let button = reshiki::accessibility::button(
            format!("xtb-level-{}", method.label().to_lowercase()),
            match refusal {
                Some(reason) => format!("{}: {reason}", method.label()),
                None => method.label().into(),
            },
            text(method.label()).size(12).center().width(Length::Fill),
        )
        .padding([6, 4])
        .checked(active)
        .style(control(active))
        .width(METHOD_WIDTH)
        .on_press_maybe(set(Level { method, ..level }).filter(|_| refusal.is_none()));
        match refusal {
            Some(reason) => hover_hint(button, reason, tooltip::Position::Top).into(),
            None => button.into(),
        }
    }))
    .spacing(4);
    // What the chosen method is for, then why the greyed ones are.
    let purpose = match level.method {
        XtbMethod::GXtb => Some("More accurate, slower"),
        XtbMethod::GfnFf => Some("Fast, geometry only"),
        XtbMethod::Gfn2Xtb => None,
    }
    .filter(|_| task.refusal(level.method).is_none());
    let refused = task.refusal(level.method).is_some();
    let notes: Vec<_> =
        purpose
            .map(str::to_owned)
            .into_iter()
            .chain(METHODS.into_iter().filter_map(|method| {
                Some(format!("{}: {}", method.label(), task.refusal(method)?))
            }))
            .collect();
    // One wrapping row keeps the sheet's review in view above it.
    let menus = row![
        text("Level").size(13),
        methods,
        row![text("Solvent").size(12), solvent(level, idle)]
            .spacing(6)
            .align_y(Alignment::Center),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .wrap()
    .vertical_spacing(5);
    let mut block = column![menus].spacing(4);
    if !notes.is_empty() {
        let tone = if refused { Tone::Warning } else { Tone::Muted };
        block = block.push(line(notes.join(" · "), tone));
    }
    block.into()
}

/// The solvent menu, or the fixed medium while a run goes or for GFN-FF.
fn solvent<'a>(level: Level, idle: bool) -> Element<'a, Message> {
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
            .width(SOLVENT_WIDTH),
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

/// The single-molecule Level line under Run: method and solvent menus, and
/// More settings… while the card's advanced settings are folded. `locked`
/// is why the method is fixed, as by a conformer search's xTB minimizer.
pub(crate) fn molecule_line<'a>(
    level: Level,
    locked: Option<String>,
    idle: bool,
    advanced: bool,
) -> Element<'a, Message> {
    let method: Element<'a, Message> = if idle && locked.is_none() {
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
    let menus = row![text("Level").size(12), method, solvent(level, idle)]
        .spacing(6)
        .align_y(Alignment::Center);
    let mut column = column![menus].spacing(2);
    if let Some(reason) = locked {
        column = column.push(line(reason, Tone::Muted));
    }
    if !advanced {
        column = column.push(
            accessible_command(
                "xtb-level-more",
                "More xTB settings: accuracy, temperature, threads",
                "More settings…",
            )
            .style(iced::widget::button::text)
            .padding([2, 0])
            .on_press(Message::Xtb(Action::Advanced)),
        );
    }
    column.into()
}

#[cfg(test)]
mod tests;
