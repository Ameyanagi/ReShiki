//! ORCA's TD-DFT/TDA state, one-photon spectrum and NTO output sections.

use reshiki_qcdata::{ExcitationConfiguration, ExcitationDirection, ExcitedState, NtoPair};

use super::excited::{finite, orbital};

const ABSORPTION: &str = "ABSORPTION SPECTRUM VIA TRANSITION ELECTRIC DIPOLE MOMENTS";
const CD_LENGTH: &str = "CD SPECTRUM VIA TRANSITION ELECTRIC DIPOLE MOMENTS";
const CD_VELOCITY: &str = "CD SPECTRUM VIA TRANSITION VELOCITY DIPOLE MOMENTS";

pub(super) fn is_state_section(line: &str) -> bool {
    line.starts_with("TD-DFT") && line.contains(" EXCITED STATES")
}

#[derive(Clone, Copy)]
enum Section {
    States(Option<u32>),
    Absorption,
    CdLength,
    CdVelocity,
    /// The NTO pairs of the state at this position.
    Nto(usize),
    Other,
}

pub(super) fn read(lines: &[&str]) -> Vec<ExcitedState> {
    let mut states: Vec<ExcitedState> = Vec::new();
    let mut section = Section::Other;
    let mut table_has_ev = false;
    let mut table_has_rows = false;
    for line in lines {
        let line = line.trim();
        let spectrum = match line {
            ABSORPTION => Some(Section::Absorption),
            "CD SPECTRUM" | CD_LENGTH => Some(Section::CdLength),
            CD_VELOCITY => Some(Section::CdVelocity),
            _ => None,
        };
        if is_state_section(line) {
            let manifold = if line.contains("(SINGLETS)") {
                Some(1)
            } else if line.contains("(TRIPLETS)") {
                Some(3)
            } else {
                None
            };
            // A new calculation at the same geometry starts a new set of
            // manifolds. ORCA 6 numbers triplets after the singlet roots.
            if manifold != Some(3) || states.iter().any(|s| s.multiplicity == Some(3)) {
                states.clear();
            }
            section = Section::States(manifold);
        } else if let Some(spectrum) = spectrum {
            section = spectrum;
            table_has_ev = false;
            table_has_rows = false;
        } else if let Some(root) = line.strip_prefix("NATURAL TRANSITION ORBITALS FOR STATE") {
            section = Section::Other;
            // ORCA 6 prints NTOs after both manifolds. When a legacy or
            // restarted section repeats a root number, prefer the singlet.
            if let Ok(index) = root.trim().parse::<u32>()
                && let Some((at, state)) = states
                    .iter_mut()
                    .enumerate()
                    .filter(|(_, state)| state.index == index)
                    .min_by_key(|(_, state)| state.multiplicity != Some(1))
            {
                state.has_nto = true;
                state.ntos.clear();
                section = Section::Nto(at);
            }
        } else {
            match section {
                Section::States(multiplicity) => {
                    if let Some(state) = state(line, multiplicity) {
                        states.push(state);
                    } else if let Some(config) = configuration(line)
                        && let Some(state) = states.last_mut()
                    {
                        state.configurations.push(config);
                    }
                }
                Section::Absorption | Section::CdLength | Section::CdVelocity => {
                    if line.split_whitespace().any(|word| word == "(eV)") {
                        table_has_ev = true;
                    } else if let Some(row) = SpectrumRow::parse(line, table_has_ev) {
                        table_has_rows = true;
                        row.apply(&mut states, section);
                    } else if table_has_rows || line.contains(" SPECTRUM VIA ") {
                        section = Section::Other;
                    }
                }
                Section::Nto(at) => {
                    if let Some(pair) = nto(line)
                        && let Some(state) = states.get_mut(at)
                    {
                        state.ntos.push(pair);
                    }
                }
                Section::Other => {}
            }
        }
    }
    states
}

fn multiplicity_label(multiplicity: u32) -> String {
    match multiplicity {
        1 => "Singlet".into(),
        2 => "Doublet".into(),
        3 => "Triplet".into(),
        4 => "Quartet".into(),
        5 => "Quintet".into(),
        n => format!("Multiplicity {n}"),
    }
}

fn state(line: &str, manifold: Option<u32>) -> Option<ExcitedState> {
    let (index, rest) = line.strip_prefix("STATE ")?.split_once(':')?;
    let index = index.trim().parse::<u32>().ok().filter(|&n| n > 0)?;
    let (name, rest) = rest.split_once('=')?;
    if name.trim() != "E" {
        return None;
    }
    let mut fields = rest.split_whitespace();
    let (_, Some("au"), Some(ev), Some("eV"), Some(cm), Some("cm**-1" | "cm-1")) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    ) else {
        return None;
    };
    let multiplicity = fields
        .skip_while(|&word| word != "Mult")
        .nth(1)
        .and_then(|word| word.parse::<u32>().ok())
        .filter(|&n| n > 0)
        .or(manifold);
    Some(ExcitedState {
        index,
        label: multiplicity.map(multiplicity_label),
        multiplicity,
        energy_ev: finite(ev)?,
        wavelength_nm: finite(cm).filter(|&cm| cm > 0.0).map(|cm| 1e7 / cm),
        oscillator_strength: None,
        transition_dipole_e_bohr: None,
        rotatory_strength_1e40_cgs: None,
        rotatory_strength_velocity_1e40_cgs: None,
        configurations: Vec::new(),
        has_nto: false,
        ntos: Vec::new(),
    })
}

fn configuration(line: &str) -> Option<ExcitationConfiguration> {
    let (pair, contribution) = line.split_once(':')?;
    let mut pair = pair.split_whitespace();
    let from = orbital(pair.next()?, false)?;
    let direction = match pair.next()? {
        "->" => ExcitationDirection::Excitation,
        "<-" => ExcitationDirection::DeExcitation,
        _ => return None,
    };
    let to = orbital(pair.next()?, false)?;
    let weight = finite(contribution.split_whitespace().next()?)?;
    let coefficient = contribution.split_once("c=").and_then(|(_, value)| {
        finite(
            value
                .split_once(')')
                .map_or(value, |(value, _)| value)
                .trim(),
        )
    });
    Some(ExcitationConfiguration {
        from,
        to,
        direction,
        coefficient,
        weight: Some(weight),
    })
}

/// An NTO pair line such as `7a ->   8a  : n=  0.99843734`.
fn nto(line: &str) -> Option<NtoPair> {
    let (pair, weight) = line.split_once(':')?;
    let mut pair = pair.split_whitespace();
    let hole = orbital(pair.next()?, false)?;
    if pair.next()? != "->" {
        return None;
    }
    let electron = orbital(pair.next()?, false)?;
    let weight = finite(weight.trim().strip_prefix("n=")?.trim())?;
    Some(NtoPair {
        hole,
        electron,
        weight,
        coefficients: Vec::new(),
    })
}

struct SpectrumRow<'a> {
    index: u32,
    multiplicity: Option<u32>,
    symmetry: &'a str,
    energy_ev: f64,
    printed_ev: bool,
    wavelength_nm: Option<f64>,
    strength: f64,
    dipole: Option<[f64; 3]>,
}

impl<'a> SpectrumRow<'a> {
    fn parse(line: &'a str, table_has_ev: bool) -> Option<Self> {
        let mut multiplicity = None;
        let mut symmetry = "";
        let (index, modern, mut fields) = if let Some((from, to)) = line.split_once("->") {
            // ORCA 6 prints ground-to-excited labels such as 0-1A -> 2-1A
            // or, when using symmetry, 0-1 Ag -> 2-1 Au.
            let (from_index, _) = from.trim().split_once('-')?;
            if from_index != "0" {
                return None;
            }
            let mut fields = to.split_whitespace();
            let (index, label) = fields.next()?.split_once('-')?;
            let digits = label.bytes().take_while(u8::is_ascii_digit).count();
            let (mult, sym) = label.split_at_checked(digits)?;
            multiplicity = mult.parse::<u32>().ok().filter(|&n| n > 0);
            symmetry = sym;
            (index.parse::<u32>().ok()?, true, fields)
        } else {
            // Older ORCA and ORCA's numeric state tables.
            let mut fields = line.split_whitespace();
            (fields.next()?.parse::<u32>().ok()?, false, fields)
        };
        let printed_ev = modern || table_has_ev;
        let mut first = fields.next()?;
        if modern && finite(first).is_none() {
            if symmetry.is_empty() {
                symmetry = first;
            }
            first = fields.next()?;
        }
        let (energy, cm) = if printed_ev {
            (Some(finite(first)?), finite(fields.next()?)?)
        } else {
            (None, finite(first)?)
        };
        let wavelength_nm = finite(fields.next()?).filter(|&nm| nm > 0.0);
        let strength = finite(fields.next()?)?;
        let dipole = match (
            fields.nth(1).and_then(finite),
            fields.next().and_then(finite),
            fields.next().and_then(finite),
        ) {
            (Some(x), Some(y), Some(z)) => Some([x, y, z]),
            _ => None,
        };
        Some(Self {
            index,
            multiplicity,
            symmetry,
            energy_ev: energy.unwrap_or(cm * 0.000_123_984_198_433_2),
            printed_ev,
            wavelength_nm,
            strength,
            dipole,
        })
    }

    fn apply(self, states: &mut [ExcitedState], section: Section) {
        let distance = |state: &ExcitedState| (state.energy_ev - self.energy_ev).abs();
        let Some(state) = states
            .iter_mut()
            .filter(|s| {
                s.index == self.index
                    && s.multiplicity
                        .zip(self.multiplicity)
                        .is_none_or(|(a, b)| a == b)
                    && distance(s) < 0.002
            })
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        else {
            return;
        };
        match section {
            Section::Absorption => {
                if self.printed_ev {
                    state.energy_ev = self.energy_ev;
                }
                if self.wavelength_nm.is_some() {
                    state.wavelength_nm = self.wavelength_nm;
                }
                state.oscillator_strength = Some(self.strength);
                state.transition_dipole_e_bohr = self.dipole;
                state.multiplicity = state.multiplicity.or(self.multiplicity);
                if let Some(mult) = state.multiplicity {
                    let label = multiplicity_label(mult);
                    state.label = Some(if self.symmetry.is_empty() {
                        label
                    } else {
                        format!("{label}-{}", self.symmetry)
                    });
                }
            }
            Section::CdLength => state.rotatory_strength_1e40_cgs = Some(self.strength),
            Section::CdVelocity => state.rotatory_strength_velocity_1e40_cgs = Some(self.strength),
            _ => {}
        }
    }
}
