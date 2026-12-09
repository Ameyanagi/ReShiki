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

/// Warns when an odd core puts the method's valence spin, `uhf` unpaired
/// electrons, a parity away from the molecule's full electron count: "GFN2-xTB
/// keeps Ce's 4f electron in its core: calculated as 0 unpaired valence
/// electrons." `core` is per atom. Only GFN2's Ce, Nd, Sm, Gd, Dy, Er and Yb
/// have odd cores, each holding the 4f electrons beyond xenon's 54.
pub fn valence_spin_warning(
    method: XtbMethod,
    numbers: &[u8],
    core: &[u32],
    uhf: u32,
) -> Option<String> {
    if core.iter().sum::<u32>() % 2 == 0 {
        return None;
    }
    let mut odd: Vec<(u8, u32)> = numbers
        .iter()
        .zip(core)
        .filter(|(_, core)| *core % 2 == 1)
        .map(|(&z, &core)| (z, core))
        .collect();
    odd.sort_unstable();
    odd.dedup();
    let held = match odd.as_slice() {
        [(z, 55)] => format!("{}'s 4f electron", symbol(*z)),
        [(z, _)] => format!("{}'s 4f electrons", symbol(*z)),
        _ => {
            let symbols: Vec<_> = odd.iter().map(|(z, _)| symbol(*z)).collect();
            format!("the 4f electrons of {}", symbols.join(" and "))
        }
    };
    let plural = if uhf == 1 { "" } else { "s" };
    Some(format!(
        "{} keeps {held} in its core: calculated as {uhf} unpaired valence electron{plural}.",
        method.label()
    ))
}

/// g-xTB in its own (xtb68) conventions reports the α frontier gap.
pub fn xtb68(result: &CalcResult) -> bool {
    matches!(&result.settings, qcdata::Settings::Xtb(s) if s.conventions == qcdata::XtbConventions::Xtb68)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_odd_core_warns_with_the_element_and_the_valence_spin() {
        assert_eq!(
            valence_spin_warning(XtbMethod::Gfn2Xtb, &[58, 9, 9, 9], &[55, 2, 2, 2], 0).as_deref(),
            Some(
                "GFN2-xTB keeps Ce's 4f electron in its core: calculated as 0 unpaired valence electrons."
            )
        );
        assert_eq!(
            valence_spin_warning(XtbMethod::Gfn2Xtb, &[60, 58, 58, 8], &[57, 55, 55, 2], 1)
                .as_deref(),
            Some(
                "GFN2-xTB keeps the 4f electrons of Ce and Nd in its core: calculated as 1 unpaired valence electron."
            )
        );
        // Even cores, as in water or Ce₂O₃, keep both counts' parity.
        assert_eq!(
            valence_spin_warning(XtbMethod::Gfn2Xtb, &[8, 1, 1], &[2, 0, 0], 0),
            None
        );
        assert_eq!(
            valence_spin_warning(
                XtbMethod::Gfn2Xtb,
                &[58, 58, 8, 8, 8],
                &[55, 55, 2, 2, 2],
                0
            ),
            None
        );
    }
}
