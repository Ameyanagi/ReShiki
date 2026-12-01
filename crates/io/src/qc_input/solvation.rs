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

    /// The model used by the writer for this program.
    pub fn for_program(self, program: Program) -> Self {
        match (program, self) {
            (Program::Gamess, Self::Cpcm(solvent)) if self.gamess_name().is_none() => {
                Self::Smd(solvent)
            }
            _ => self,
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

        let keywords: &[&str] = match program {
            Program::Gaussian => &["SCRF"],
            Program::Orca => &["CPCM", "%CPCM", "SMD", "ALPB", "CPCMC", "COSMORS"],
            Program::Gamess => &["$PCM", "$COSGMS"],
            Program::Xyz => &[],
        };
        let comment = match program {
            Program::Orca => Some('#'),
            Program::Gamess => Some('!'),
            _ => None,
        };
        if extra
            .split(['\r', '\n'])
            .flat_map(|line| {
                let mut commented = false;
                line.split('"').step_by(2).map_while(move |segment| {
                    if commented {
                        return None;
                    }
                    if let Some((code, _)) = comment.and_then(|marker| segment.split_once(marker)) {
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
        {
            return Err(Error::Invalid(
                "Solvation in Extra keywords. Choose Gas phase.".into(),
            ));
        }
        Ok(())
    }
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
