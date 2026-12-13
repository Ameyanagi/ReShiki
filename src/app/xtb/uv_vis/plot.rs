//! Axes, curve and sticks of a UV-Vis plot, shared by the tab's chart and
//! the placed or exported figure.
use reshiki::graphics::UvFigure;
use reshiki::qcdata::uv_vis::{self, Broadening, HC_EV_NM, Spectrum};
use reshiki::qcdata::{Error, ExcitedState};

/// A value axis from zero with round ticks.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Axis {
    pub max: f64,
    pub step: f64,
    pub ticks: Vec<f64>,
}

impl Axis {
    /// At most five intervals above zero, with 5% headroom over `top`.
    pub(crate) fn up_to(top: f64) -> Self {
        let top = if top.is_finite() && top > 0. {
            top * 1.05
        } else {
            1.
        };
        let step = nice_step(top, 5);
        let max = (top / step).ceil() * step;
        let ticks = (0..=(max / step).round() as usize)
            .map(|i| i as f64 * step)
            .collect();
        Self { max, step, ticks }
    }
}

/// The smallest 1, 2, 2.5 or 5 × 10ⁿ step giving at most `count` intervals.
pub(crate) fn nice_step(span: f64, count: usize) -> f64 {
    let rough = span / count as f64;
    let power = 10_f64.powf(rough.log10().floor());
    [1., 2., 2.5, 5., 10.]
        .into_iter()
        .map(|m| m * power)
        .find(|step| span / step <= count as f64 + 1e-9)
        .unwrap_or(10. * power)
}

/// Tick text with as many digits as the step needs, so neighbouring ticks
/// always differ: fixed decimals for steps of 0.001 and up, else scientific
/// notation ("1.5e−7") with enough mantissa digits to resolve the step.
pub(crate) fn tick_text(value: f64, step: f64) -> String {
    let step_exponent = step.log10().floor();
    // A 2.5 step needs one digit more than its exponent.
    let mantissa = step / 10_f64.powf(step_exponent);
    let extra = usize::from((mantissa - mantissa.round()).abs() > 0.01);
    if step_exponent >= -3. {
        let decimals = (-step_exponent).max(0.) as usize + extra;
        return format!("{value:.decimals$}");
    }
    if value == 0. {
        return "0".into();
    }
    // Round first so 9.999…e−8 reads as 1e−7 with the right exponent.
    let value_exponent = (value.abs() * (1. + 1e-9)).log10().floor();
    let digits = (value_exponent - step_exponent).max(0.) as usize + extra;
    format!("{value:.digits$e}").replace('-', "−")
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Plot {
    pub energy_axis: bool,
    /// The x axis ends in nm or eV, `lo` < `hi`.
    pub lo: f64,
    pub hi: f64,
    pub x_step: f64,
    pub x_ticks: Vec<f64>,
    /// x and ε in M⁻¹ cm⁻¹.
    pub curve: Vec<[f64; 2]>,
    /// x, f and the band's index in the figure, for bands in range.
    pub sticks: Vec<(f64, f64, usize)>,
    /// The left axis in units of 10^`eps_power` M⁻¹ cm⁻¹.
    pub eps: Axis,
    pub eps_power: i32,
    pub f: Axis,
}

impl Plot {
    pub(crate) fn new(figure: &UvFigure) -> Self {
        let (lo, hi) = if figure.energy_axis {
            (HC_EV_NM / figure.to_nm, HC_EV_NM / figure.from_nm)
        } else {
            (figure.from_nm, figure.to_nm)
        };
        let x_step = nice_step(hi - lo, 7);
        let x_ticks = ((lo / x_step).ceil() as i64..=(hi / x_step).floor() as i64)
            .map(|i| i as f64 * x_step)
            .collect();
        let mut plot = Self {
            energy_axis: figure.energy_axis,
            lo,
            hi,
            x_step,
            x_ticks,
            curve: Vec::new(),
            sticks: Vec::new(),
            eps: Axis::up_to(0.),
            eps_power: 0,
            f: Axis::up_to(0.),
        };
        // One grid even in energy, its ends exactly the range's, serves the
        // tab and every figure, so they draw the same ε.
        let energies = grid(figure);
        let wavelengths: Vec<_> = energies.iter().map(|&e| HC_EV_NM / e).collect();
        if let Ok(curve) = uv_vis::broaden_curve(&states(figure), &wavelengths, broadening(figure))
        {
            let last = curve.len().saturating_sub(1);
            plot.curve = curve
                .iter()
                .zip(&energies)
                .enumerate()
                .map(|(i, (point, &energy))| {
                    let x = match (i, figure.energy_axis) {
                        (0, true) => lo,
                        (i, true) if i == last => hi,
                        (0, false) => hi,
                        (i, false) if i == last => lo,
                        _ => plot.x_of_energy(energy),
                    };
                    [x, point.molar_absorptivity]
                })
                .collect();
            if !figure.energy_axis {
                plot.curve.reverse();
            }
        }
        plot.sticks = figure
            .bands
            .iter()
            .enumerate()
            .map(|(i, &[energy, f])| (plot.x_of_energy(energy), f, i))
            .filter(|&(x, ..)| (lo..=hi).contains(&x))
            .collect();
        let top = plot.curve.iter().map(|p| p[1]).fold(0., f64::max);
        plot.eps_power = if top >= 1000. {
            top.log10().floor() as i32
        } else {
            0
        };
        plot.eps = Axis::up_to(top / 10_f64.powi(plot.eps_power));
        plot.f = Axis::up_to(plot.sticks.iter().map(|s| s.1).fold(0., f64::max));
        plot
    }

    pub(crate) fn nm(&self, x: f64) -> f64 {
        if self.energy_axis { HC_EV_NM / x } else { x }
    }

    pub(crate) fn x_of_energy(&self, energy_ev: f64) -> f64 {
        if self.energy_axis {
            energy_ev
        } else {
            HC_EV_NM / energy_ev
        }
    }

    /// 0 at the left end, 1 at the right.
    pub(crate) fn fraction(&self, x: f64) -> f64 {
        (x - self.lo) / (self.hi - self.lo)
    }

    /// ε as a fraction of the left axis.
    pub(crate) fn eps_fraction(&self, eps: f64) -> f64 {
        eps / 10_f64.powi(self.eps_power) / self.eps.max
    }

    pub(crate) fn f_fraction(&self, f: f64) -> f64 {
        f / self.f.max
    }

    pub(crate) fn x_title(&self) -> &'static str {
        if self.energy_axis {
            "Energy (eV)"
        } else {
            "Wavelength (nm)"
        }
    }

    /// "ε (10⁴ M⁻¹ cm⁻¹)" with superscripts written as Unicode.
    pub(crate) fn eps_title(&self) -> String {
        if self.eps_power == 0 {
            "ε (M⁻¹ cm⁻¹)".into()
        } else {
            format!("ε (10{} M⁻¹ cm⁻¹)", superscript(self.eps_power))
        }
    }

    /// The broadened spectrum at the sticks' energies, for the copied table.
    pub(crate) fn spectrum(&self, figure: &UvFigure) -> Result<Spectrum, Error> {
        broaden(figure, &[])
    }

    /// The curve every nm (every 0.01 eV on an energy axis) with its sticks, for CSV.
    pub(crate) fn export_grid(&self, figure: &UvFigure) -> Result<Spectrum, Error> {
        let step = if self.energy_axis { 0.01 } else { 1. };
        let count = ((self.hi - self.lo) / step).floor() as usize;
        let wavelengths: Vec<_> = (0..=count)
            .map(|i| self.nm(self.lo + i as f64 * step))
            .collect();
        broaden(figure, &wavelengths)
    }
}

/// Samples at most an eighth of a width apart in energy, at least 200 and
/// at most [`MAX_SAMPLES`], from the range's low to its high energy exactly.
fn grid(figure: &UvFigure) -> Vec<f64> {
    let (low, high) = (HC_EV_NM / figure.to_nm, HC_EV_NM / figure.from_nm);
    let count =
        (((high - low) / (figure.width_ev / 8.)).ceil() as usize + 1).clamp(200, MAX_SAMPLES);
    (0..count)
        .map(|i| {
            if i + 1 == count {
                high
            } else {
                low + (high - low) * i as f64 / (count - 1) as f64
            }
        })
        .collect()
}

/// The most curve samples a plot takes; wider spacing beyond it is fine.
pub(crate) const MAX_SAMPLES: usize = 20_000;

fn broadening(figure: &UvFigure) -> Broadening {
    Broadening {
        shape: figure.shape,
        width_ev: figure.width_ev,
    }
}

fn states(figure: &UvFigure) -> Vec<ExcitedState> {
    figure
        .bands
        .iter()
        .enumerate()
        .map(|(i, &[energy_ev, f])| ExcitedState {
            index: i as u32 + 1,
            label: None,
            multiplicity: None,
            energy_ev,
            wavelength_nm: None,
            oscillator_strength: Some(f),
            transition_dipole_e_bohr: None,
            rotatory_strength_1e40_cgs: None,
            rotatory_strength_velocity_1e40_cgs: None,
            configurations: Vec::new(),
            has_nto: false,
            ntos: Vec::new(),
        })
        .collect()
}

fn broaden(figure: &UvFigure, wavelengths: &[f64]) -> Result<Spectrum, Error> {
    uv_vis::broaden(&states(figure), wavelengths, broadening(figure))
}

fn superscript(n: i32) -> String {
    n.to_string()
        .chars()
        .map(|c| match c {
            '-' => '⁻',
            '0' => '⁰',
            '1' => '¹',
            '2' => '²',
            '3' => '³',
            '4' => '⁴',
            '5' => '⁵',
            '6' => '⁶',
            '7' => '⁷',
            '8' => '⁸',
            _ => '⁹',
        })
        .collect()
}
