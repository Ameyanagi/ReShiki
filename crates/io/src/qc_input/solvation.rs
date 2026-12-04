//! Solvent choices shared by the input dialog and program writers.

use std::fmt;

use serde::{Deserialize, Serialize};

use super::{Error, Program};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Solvent {
    Water,
    Methanol,
    Ethanol,
    Acetonitrile,
    Dmso,
    Dmf,
    Thf,
    Dichloromethane,
    Chloroform,
    Toluene,
    Hexane,
    Acetone,
}

impl Solvent {
    pub const ALL: [Self; 12] = [
        Self::Water,
        Self::Methanol,
        Self::Ethanol,
        Self::Acetonitrile,
        Self::Dmso,
        Self::Dmf,
        Self::Thf,
        Self::Dichloromethane,
        Self::Chloroform,
        Self::Toluene,
        Self::Hexane,
        Self::Acetone,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::Water => "Water",
            Self::Methanol => "Methanol",
            Self::Ethanol => "Ethanol",
            Self::Acetonitrile => "Acetonitrile",
            Self::Dmso => "DMSO",
            Self::Dmf => "DMF",
            Self::Thf => "THF",
            Self::Dichloromethane => "Dichloromethane",
            Self::Chloroform => "Chloroform",
            Self::Toluene => "Toluene",
            Self::Hexane => "Hexane",
            Self::Acetone => "Acetone",
        }
    }

    pub(super) fn gaussian(self) -> &'static str {
        match self {
            Self::Dmso => "DiMethylSulfoxide",
            Self::Dmf => "n,n-DiMethylFormamide",
            Self::Thf => "TetraHydroFuran",
            Self::Hexane => "n-Hexane",
            _ => self.label(),
        }
    }
}

impl fmt::Display for Solvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Solvation {
    #[default]
    GasPhase,
    Smd(Solvent),
    Cpcm(Solvent),
}

impl Solvation {
    pub fn is_gas_phase(&self) -> bool {
        *self == Self::GasPhase
    }

    pub fn solvent(self) -> Option<Solvent> {
        match self {
            Self::GasPhase => None,
            Self::Smd(solvent) | Self::Cpcm(solvent) => Some(solvent),
        }
    }

    pub(super) fn gamess_name(self) -> Option<&'static str> {
        use Solvent::*;

        Some(match self {
            Self::Smd(Acetonitrile) => "ACETNTRL",
            Self::Smd(Dmf) => "DMF",
            Self::Smd(Hexane) => "HEXANE",
            Self::Smd(Dichloromethane) => "DCM",
            Self::Smd(Methanol) => "METHANOL",
            Self::Smd(Ethanol) => "ETHANOL",
            Self::Cpcm(Dichloromethane) => "CH2CL2",
            Self::Cpcm(Methanol) => "CH3OH",
            Self::Cpcm(Ethanol) => "C2H5OH",
            Self::Smd(Water) | Self::Cpcm(Water) => "WATER",
            Self::Smd(Dmso) | Self::Cpcm(Dmso) => "DMSO",
            Self::Smd(Thf) | Self::Cpcm(Thf) => "THF",
            Self::Smd(Chloroform) | Self::Cpcm(Chloroform) => "CHCL3",
            Self::Smd(Toluene) | Self::Cpcm(Toluene) => "TOLUENE",
            Self::Smd(Acetone) | Self::Cpcm(Acetone) => "ACETONE",
            Self::GasPhase | Self::Cpcm(Acetonitrile | Dmf | Hexane) => return None,
        })
    }

    pub(super) fn validate(self, program: Program, extra: &str) -> Result<(), Error> {
        if self.is_gas_phase() {
            return Ok(());
        }
        if let Some(solvent) = self.solvent()
            && program == Program::Gamess
            && self.gamess_name().is_none()
        {
            return Err(Error::Invalid(format!(
                "GAMESS has no {self} for {solvent}. Choose SMD or another solvent."
            )));
        }

        let conflict = match program {
            Program::Gaussian => gaussian_route_has_keyword(extra, "SCRF"),
            Program::Orca => extra_has_keyword(
                extra,
                '#',
                &["CPCM", "%CPCM", "SMD", "ALPB", "CPCMC", "COSMORS"],
            ),
            Program::Gamess => extra_has_keyword(extra, '!', &["$PCM", "$COSGMS"]),
            Program::Xyz => false,
        };
        if conflict {
            return Err(Error::Invalid(
                "Solvation in Extra keywords. Choose Gas phase.".into(),
            ));
        }
        Ok(())
    }
}

pub(super) fn gaussian_route_has_keyword(route: &str, key: &str) -> bool {
    gaussian_route_items(route)
        .filter_map(|(_, item)| item.split(['(', '=', '!']).next())
        .any(|keyword| keyword.eq_ignore_ascii_case(key))
}

pub(super) fn gaussian_route_items(route: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut depth = 0usize;
    let mut quoted = false;
    let mut commented = false;
    route
        .split(move |c: char| {
            if commented {
                return false;
            }
            if c == '"' {
                quoted = !quoted;
            } else if !quoted {
                match c {
                    '(' => depth += 1,
                    ')' => depth = depth.saturating_sub(1),
                    // Extra keywords are written on one route line.
                    '!' => commented = true,
                    _ => return depth == 0 && (c.is_ascii_whitespace() || matches!(c, ',' | '/')),
                }
            }
            false
        })
        .scan(0, |next, item| {
            let start = *next;
            // Every route separator above is one ASCII byte.
            *next += item.len() + 1;
            Some((start, item))
        })
}

fn extra_has_keyword(extra: &str, comment: char, keywords: &[&str]) -> bool {
    extra
        .split(['\r', '\n'])
        .flat_map(|line| {
            let mut commented = false;
            line.split('"').step_by(2).map_while(move |segment| {
                if commented {
                    return None;
                }
                if let Some((code, _)) = segment.split_once(comment) {
                    commented = true;
                    return Some(code);
                }
                Some(segment)
            })
        })
        .flat_map(str::split_ascii_whitespace)
        .filter_map(|word| word.split(['(', '=', ',']).next())
        .any(|word| {
            keywords
                .iter()
                .any(|keyword| word.eq_ignore_ascii_case(keyword))
        })
}

impl fmt::Display for Solvation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::GasPhase => "Gas phase",
            Self::Smd(_) => "SMD",
            Self::Cpcm(_) => "CPCM",
        })
    }
}
