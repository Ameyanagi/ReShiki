//! Electronic excited states and their reported orbital contributions.

use std::mem::size_of_val;

use serde::{Deserialize, Serialize};

use crate::{Error, Spin};

/// An electronic excited state reported by a quantum chemistry program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExcitedState {
    /// One-based root number as printed by the program.
    pub index: u32,
    /// Reported multiplicity and/or symmetry label (for example, `Singlet-A'`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Spin multiplicity, when the program assigns one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multiplicity: Option<u32>,
    /// Excitation energy in eV.
    pub energy_ev: f64,
    /// The vacuum wavelength in nm, when the excitation energy is positive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wavelength_nm: Option<f64>,
    /// Dimensionless length-gauge electric-dipole oscillator strength, if reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oscillator_strength: Option<f64>,
    /// Length-gauge transition electric dipole xyz in elementary charge times bohr.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition_dipole_e_bohr: Option<[f64; 3]>,
    /// Length-gauge rotatory strength in units of 10⁻⁴⁰ cgs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotatory_strength_1e40_cgs: Option<f64>,
    /// Velocity-gauge rotatory strength in units of 10⁻⁴⁰ cgs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotatory_strength_velocity_1e40_cgs: Option<f64>,
    /// Configuration contributions that passed the producer's printing threshold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub configurations: Vec<ExcitationConfiguration>,
    /// The producer reported a natural transition orbital analysis for this state.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_nto: bool,
    /// The natural transition orbital pairs the producer printed, strongest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ntos: Vec<NtoPair>,
}

/// A natural transition orbital pair: the hole, the electron and the share
/// of the excitation they carry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NtoPair {
    /// Hole NTO, numbered as in the state's NTO file.
    pub hole: OrbitalRef,
    /// Electron NTO, numbered as in the state's NTO file.
    pub electron: OrbitalRef,
    /// The pair's weight as a fraction (ORCA's `n`).
    pub weight: f64,
    /// Hole then electron AO coefficients in the result's basis, when the
    /// state's NTO file was read.
    #[serde(
        with = "crate::compact::f32",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub coefficients: Vec<f64>,
}

/// A molecular orbital in the program's original ordering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrbitalRef {
    /// Zero-based orbital number within its spin channel. Gaussian's printed numbers
    /// are converted from one-based numbering.
    pub index: u32,
    /// Explicit spin channel. Restricted Gaussian pairs omit the suffix.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spin: Option<Spin>,
    /// Energy-sorted orbital row when it differs from the source index.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<u32>,
}

impl OrbitalRef {
    /// Zero-based index into the paired orbital set's energy and coefficient rows.
    pub fn row_index(self) -> u32 {
        self.row.unwrap_or(self.index)
    }
}

/// Whether the contribution is an excitation or an RPA de-excitation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExcitationDirection {
    Excitation,
    DeExcitation,
}

/// A canonical-MO pair and its contribution as printed by the producing program.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExcitationConfiguration {
    /// Occupied orbital (the number to the left of the printed arrow).
    pub from: OrbitalRef,
    /// Virtual orbital (the number to the right of the printed arrow).
    pub to: OrbitalRef,
    pub direction: ExcitationDirection,
    /// Signed amplitude, when printed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coefficient: Option<f64>,
    /// ORCA's printed weight or Gaussian's squared amplitude (2c² for restricted
    /// pairs, c² for spin-resolved pairs). This is the magnitude of an individual
    /// contribution. RPA direction and the printing threshold affect its role
    /// in the state's normalization.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
}

/// NTO pairs with at least this share of their state are shown, and only
/// they keep their coefficients.
pub const NTO_SHOWN_SHARE: f64 = 0.05;

/// Two NTO weights agree within this: ORCA prints `n` with eight decimals
/// and the NTO file's occupations with six.
pub const NTO_WEIGHT_TOLERANCE: f64 = 1e-5;

impl ExcitedState {
    /// `pair`'s share of the state's excitation. ORCA normalizes `n` to 1
    /// per state, summed over both spins: with `NTOThresh 0`, TDA states sum
    /// to exactly 1 (OH doublet, α and β together) and full TD-DFT states to
    /// slightly more (1.001–1.03 for formaldehyde, up to 1.09 for OH), as
    /// the amplitudes include the de-excitation part. So the share is `n`
    /// itself, whatever the print threshold left out, scaled down only when
    /// the printed pairs pass 1, so it never reads over 100%.
    pub fn nto_share(&self, pair: &NtoPair) -> f64 {
        let printed: f64 = self.ntos.iter().map(|p| p.weight).sum();
        pair.weight / printed.max(1.0)
    }

    pub(crate) fn validate(&self) -> Result<(), Error> {
        if self.index == 0
            || self.multiplicity == Some(0)
            || !self.energy_ev.is_finite()
            || self
                .wavelength_nm
                .is_some_and(|nm| !nm.is_finite() || nm <= 0.0)
            || self.oscillator_strength.is_some_and(|f| !f.is_finite())
            || self
                .transition_dipole_e_bohr
                .iter()
                .flatten()
                .any(|x| !x.is_finite())
            || [
                self.rotatory_strength_1e40_cgs,
                self.rotatory_strength_velocity_1e40_cgs,
            ]
            .into_iter()
            .flatten()
            .any(|r| !r.is_finite())
            || self.ntos.iter().any(|nto| {
                !nto.weight.is_finite() || nto.coefficients.iter().any(|c| !c.is_finite())
            })
            || self.configurations.iter().any(|config| {
                (config.coefficient.is_none() && config.weight.is_none())
                    || config.coefficient.is_some_and(|c| !c.is_finite())
                    || config.weight.is_some_and(|w| !w.is_finite())
            })
        {
            return Err(Error::Invalid(format!(
                "Invalid excited state {}",
                self.index
            )));
        }
        Ok(())
    }

    pub(crate) fn heap_bytes(&self) -> usize {
        self.label.as_ref().map_or(0, String::len)
            + size_of_val(self.configurations.as_slice())
            + self
                .ntos
                .iter()
                .map(|nto| size_of_val(nto) + size_of_val(nto.coefficients.as_slice()))
                .sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(weights: &[f64]) -> ExcitedState {
        let mut state: ExcitedState =
            serde_json::from_value(serde_json::json!({"index": 1, "energy_ev": 9.0})).unwrap();
        state.ntos = weights
            .iter()
            .enumerate()
            .map(|(i, &weight)| {
                let orbital = |index| OrbitalRef {
                    index,
                    spin: Some(Spin::Alpha),
                    row: None,
                };
                NtoPair {
                    hole: orbital(10 - i as u32),
                    electron: orbital(11 + i as u32),
                    weight,
                    coefficients: Vec::new(),
                }
            })
            .collect();
        state
    }

    #[test]
    fn an_nto_share_does_not_depend_on_the_print_threshold() {
        // CO₂ S9: NTOThresh 0.001 prints more pairs than 0.1; n stays the same.
        let all = state(&[0.80411357, 0.15, 0.03]);
        let few = state(&[0.80411357]);
        assert_eq!(all.nto_share(&all.ntos[0]), 0.80411357);
        assert_eq!(few.nto_share(&few.ntos[0]), 0.80411357);
        // Full TD-DFT can print a little over 1 in all (OH D1: 1.0887 with
        // NTOThresh 0): shares are scaled so they never read over 100%.
        let rpa = state(&[1.088341, 0.000371]);
        let share = rpa.nto_share(&rpa.ntos[0]);
        assert!((share - 1.088341 / 1.088712).abs() < 1e-12 && share <= 1.);
    }
}
