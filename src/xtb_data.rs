//! Calculation levels and run metadata shared by xTB callers.
use crate::{
    qcdata::{self, CalcResult, XtbMethod},
    science::{self, SOLVENTS},
};
use reshiki_xtb_jobs::{Evaluation, OPTIMIZER_SEPARATOR, method::supports_solvent};

#[doc(hidden)]
pub mod arrow;
pub mod species;
pub mod ts;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Level {
    pub method: XtbMethod,
    /// One of [`SOLVENTS`]; `None` is the gas phase. GFN-FF ignores it.
    pub solvent: Option<&'static str>,
}

impl Level {
    pub const fn gas(method: XtbMethod) -> Self {
        Self {
            method,
            solvent: None,
        }
    }

    pub fn from_doc(level: &science::Level) -> Self {
        Self {
            method: level.method,
            // The file was validated against the same list.
            solvent: level
                .solvent
                .as_deref()
                .and_then(|name| SOLVENTS.into_iter().find(|s| *s == name)),
        }
    }

    pub fn to_doc(self) -> science::Level {
        science::Level {
            method: self.method,
            solvent: self.solvent.map(str::to_owned),
        }
    }

    /// The level a run actually has: GFN-FF in the gas phase.
    pub fn effective(self) -> Self {
        Self {
            solvent: self.solvent(),
            ..self
        }
    }

    /// The solvent a run uses: none with GFN-FF.
    pub fn solvent(self) -> Option<&'static str> {
        self.solvent.filter(|_| supports_solvent(self.method))
    }

    /// Whether a stored result was calculated at this level.
    pub fn matches(self, settings: &qcdata::XtbSettings) -> bool {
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
    pub fn of(settings: &qcdata::XtbSettings) -> Self {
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
    pub fn label(self) -> String {
        match self.solvent() {
            Some(solvent) => format!("{} · {solvent}", self.method.label()),
            None => self.method.label().into(),
        }
    }

    /// "Calculate reaction energy · g-xTB · water".
    pub fn button(self, action: &str) -> String {
        format!("{action} · {}", self.label())
    }
}

/// What this session knows about a run beyond the stored result.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunInfo {
    pub gap_ev: Option<f64>,
    pub near_degenerate: bool,
    pub evaluations: Vec<Evaluation>,
    pub numerics: String,
}

pub fn method_without_optimizer(method: &str) -> &str {
    method
        .split_once(OPTIMIZER_SEPARATOR)
        .map_or(method, |(base, _)| base)
}

/// "U" for 92.
pub fn symbol(z: u8) -> &'static str {
    crate::editing::ELEMENTS
        .get(usize::from(z).wrapping_sub(1))
        .copied()
        .unwrap_or("?")
}

pub use reshiki_xtb_jobs::method::valence_spin_warning;

/// g-xTB in its own (xtb68) conventions reports the α frontier gap.
pub fn xtb68(result: &CalcResult) -> bool {
    matches!(&result.settings, qcdata::Settings::Xtb(s) if s.conventions == qcdata::XtbConventions::Xtb68)
}
