//! UV–visible line broadening and spectrum CSV export.

use std::{f64::consts::PI, fmt::Write};

use serde::{Deserialize, Serialize};

use crate::{Error, ExcitedState};

/// Planck's constant times the speed of light in eV·nm.
pub const HC_EV_NM: f64 = 1_239.841_984_332;
/// Wavenumber in cm⁻¹ per eV.
pub const WAVENUMBERS_PER_EV: f64 = 1e7 / HC_EV_NM;
const GAUSSIAN_SCALE: f64 = 1.306_297_4e8;

/// Shape of an individual absorption band.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineShape {
    #[default]
    Gaussian,
    Lorentzian,
}

/// Line shape and width shared by all transitions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Broadening {
    pub shape: LineShape,
    /// Half-width in eV, measured at 1/e of the height for Gaussian bands and
    /// at half the height for Lorentzian bands.
    pub width_ev: f64,
}

impl Default for Broadening {
    fn default() -> Self {
        Self {
            shape: LineShape::Gaussian,
            width_ev: 0.4,
        }
    }
}

/// One point of the broadened absorption curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpectrumPoint {
    pub wavelength_nm: f64,
    pub energy_ev: f64,
    /// Molar absorptivity ε in M⁻¹ cm⁻¹.
    pub molar_absorptivity: f64,
}

/// A transition for an oscillator-strength stick plot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpectrumStick {
    /// Zero-based position in the input slice, including distinct spin manifolds.
    pub state: usize,
    /// Location and total broadened absorptivity at this transition's energy.
    pub point: SpectrumPoint,
    pub oscillator_strength: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Spectrum {
    /// The curve in the order of the requested wavelength grid.
    pub curve: Vec<SpectrumPoint>,
    /// The sticks in the order of the input states.
    pub sticks: Vec<SpectrumStick>,
}

impl Spectrum {
    /// Wavelength-ordered rows for copy and export. Curve samples have an
    /// empty oscillator-strength column. Each stick includes the curve value
    /// at its exact center and its own oscillator strength.
    pub fn to_csv(&self) -> String {
        let mut rows: Vec<_> = self
            .curve
            .iter()
            .map(|point| (point, None))
            .chain(
                self.sticks
                    .iter()
                    .map(|stick| (&stick.point, Some(stick.oscillator_strength))),
            )
            .collect();
        rows.sort_by(|a, b| a.0.wavelength_nm.total_cmp(&b.0.wavelength_nm));
        let mut csv = String::from(
            "wavelength_nm,energy_ev,molar_absorptivity_M-1_cm-1,oscillator_strength\n",
        );
        for (point, strength) in rows {
            let _ = write!(
                csv,
                "{},{},{},",
                point.wavelength_nm, point.energy_ev, point.molar_absorptivity
            );
            if let Some(strength) = strength {
                let _ = write!(csv, "{strength}");
            }
            csv.push('\n');
        }
        csv
    }
}

/// Evaluate the summed absorption bands on a positive vacuum wavelength grid.
///
/// With wavenumber ν̃ = 10⁷/λ and width σ̃ in cm⁻¹, a Gaussian band's molar
/// absorptivity is 1.3062974×10⁸ · f/σ̃ · exp(−((ν̃−ν̃ᵢ)/σ̃)²).
/// The prefactor gives f ≈ 4.319×10⁻⁹ ∫ε(ν̃)dν̃. Lorentzian bands use
/// 1/(1+x²) in place of exp(−x²) and divide the prefactor by √π to
/// conserve the same integrated area in wavenumber. The width converts linearly from eV
/// to cm⁻¹, so the dimensionless offset can be computed directly in eV.
///
/// The wavelength plot samples ε(10⁷/λ). The ordinate remains molar
/// absorptivity and no wavelength–wavenumber Jacobian is applied.
///
/// A stick is included for each positive energy with a finite, positive f.
/// Its wavelength is computed from the energy, independently of the printing
/// precision of the wavelength in the original output.
///
/// Each point sums only the bands within [`reach_ev`] of it: a Gaussian band
/// farther away is below e⁻²⁵ of its height, and a Lorentzian below 1/2501.
/// The bands are sorted once, so a point costs the bands near it, not all.
pub fn broaden(
    states: &[ExcitedState],
    wavelengths_nm: &[f64],
    options: Broadening,
) -> Result<Spectrum, Error> {
    let lines = Lines::new(states, options)?;
    let curve = lines.curve(wavelengths_nm)?;
    let sticks = lines
        .input
        .iter()
        .map(|&(state, energy, wavelength, oscillator_strength)| {
            Ok(SpectrumStick {
                state,
                point: lines.point(wavelength, energy)?,
                oscillator_strength,
            })
        })
        .collect::<Result<_, Error>>()?;
    Ok(Spectrum { curve, sticks })
}

/// The curve of [`broaden`] alone, without the absorptivity at each stick.
pub fn broaden_curve(
    states: &[ExcitedState],
    wavelengths_nm: &[f64],
    options: Broadening,
) -> Result<Vec<SpectrumPoint>, Error> {
    Lines::new(states, options)?.curve(wavelengths_nm)
}

/// How far from a band, in eV, [`broaden`] still adds it: 5 widths for
/// Gaussian bands, 50 for Lorentzian bands.
pub fn reach_ev(options: Broadening) -> f64 {
    options.width_ev
        * match options.shape {
            LineShape::Gaussian => 5.,
            LineShape::Lorentzian => 50.,
        }
}

struct Lines {
    options: Broadening,
    scale: f64,
    /// Input state, energy, wavelength and f, in input order.
    input: Vec<(usize, f64, f64, f64)>,
    /// Energy and f, by energy.
    sorted: Vec<(f64, f64)>,
}

impl Lines {
    fn new(states: &[ExcitedState], options: Broadening) -> Result<Self, Error> {
        let width = options.width_ev * WAVENUMBERS_PER_EV;
        let scale = GAUSSIAN_SCALE / width;
        if width <= 0.0 || !width.is_finite() || !scale.is_finite() {
            return Err(Error::Invalid(
                "Spectrum width must be finite and positive".into(),
            ));
        }
        let input: Vec<_> = states
            .iter()
            .enumerate()
            .filter_map(|(i, state)| {
                let f = state
                    .oscillator_strength
                    .filter(|&f| f.is_finite() && f > 0.0)?;
                let wavelength = HC_EV_NM / state.energy_ev;
                (state.energy_ev.is_finite() && wavelength.is_finite() && wavelength > 0.0)
                    .then_some((i, state.energy_ev, wavelength, f))
            })
            .collect();
        let mut sorted: Vec<_> = input.iter().map(|&(_, e, _, f)| (e, f)).collect();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(Self {
            options,
            scale,
            input,
            sorted,
        })
    }

    fn point(&self, wavelength_nm: f64, energy_ev: f64) -> Result<SpectrumPoint, Error> {
        let width = self.options.width_ev;
        let reach = reach_ev(self.options);
        let first = self.sorted.partition_point(|&(e, _)| e < energy_ev - reach);
        let last = self
            .sorted
            .partition_point(|&(e, _)| e <= energy_ev + reach);
        let sum: f64 = self
            .sorted
            .get(first..last)
            .unwrap_or_default()
            .iter()
            .map(|&(center, f)| {
                let x2 = ((energy_ev - center) / width).powi(2);
                f * match self.options.shape {
                    LineShape::Gaussian => (-x2).exp(),
                    LineShape::Lorentzian => 1.0 / (PI.sqrt() * (1.0 + x2)),
                }
            })
            .sum();
        let molar_absorptivity = self.scale * sum;
        if !molar_absorptivity.is_finite() {
            return Err(Error::Invalid(
                "Spectrum absorptivity is out of range".into(),
            ));
        }
        Ok(SpectrumPoint {
            wavelength_nm,
            energy_ev,
            molar_absorptivity,
        })
    }

    fn curve(&self, wavelengths_nm: &[f64]) -> Result<Vec<SpectrumPoint>, Error> {
        wavelengths_nm
            .iter()
            .map(|&wavelength| {
                let energy = HC_EV_NM / wavelength;
                if !wavelength.is_finite() || !energy.is_finite() || energy <= 0.0 {
                    return Err(Error::Invalid(
                        "Spectrum wavelengths must be finite and positive".into(),
                    ));
                }
                self.point(wavelength, energy)
            })
            .collect()
    }
}
