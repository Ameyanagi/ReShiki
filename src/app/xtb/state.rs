//! The Calculate card's settings, a run's progress and the finish decision,
//! kept free of iced and the worker so they can be tested alone.
use reshiki::document::Document;
use reshiki::qcdata::{self, XtbMethod};
use reshiki::science::StereoChange;
use reshiki_xtb_jobs::method;

pub(crate) use method::supports_scf as electronic;
pub(super) const CLOSED_SHELL: &str =
    "GFN-FF calculates closed shells only: set Unpaired electrons to 0";

pub(crate) use reshiki::calculation_result::CalcTask as Task;

/// Shown disabled, each with the reason, until their tabs arrive.
/// The methods in the card's order; GFN2-xTB is the default.
pub(crate) const METHODS: [XtbMethod; 4] = [
    XtbMethod::Gfn2Xtb,
    XtbMethod::GXtb,
    XtbMethod::GfnFf,
    XtbMethod::Mlip,
];
#[cfg(test)]
pub(crate) use reshiki::calculation_result::RETRY_TEMPERATURE_K;
/// The default when Max SCF iterations is left blank.
pub(crate) const DEFAULT_SCF_ITERATIONS: u32 = 250;
pub(crate) use reshiki::XTB_NEAR_DEGENERATE as NEAR_DEGENERATE;
/// ALPB solvents offered first; xtb also accepts these names.
pub(crate) use reshiki::science::SOLVENTS;

/// The one-line note under Method, if the method limits the card.
pub(crate) fn method_note(method: XtbMethod, solvent: bool) -> Option<&'static str> {
    match method {
        XtbMethod::GfnFf => {
            Some("No orbitals, bond orders or solvent with GFN-FF; closed shells only.")
        }
        XtbMethod::GXtb if solvent => Some(
            "g-xTB in solvent: the GFN2-xTB solvation energy (ALPB) is added to the gas-phase g-xTB energy.",
        ),
        XtbMethod::Mlip => Some("Gas phase only. Orbitals and charges need the xTB option above."),
        _ => None,
    }
}

pub(crate) use reshiki::calculation_result::JobConfig as Config;

pub(crate) use reshiki_xtb_jobs::Failure;

pub(super) trait FailureDetails {
    fn explain(&self, method: XtbMethod, numbers: &[u8]) -> (String, String);
}

impl FailureDetails for Failure {
    /// The error card's plain sentence and its grey second line. `numbers`
    /// are the frame's atomic numbers, when the run got that far.
    fn explain(&self, method: XtbMethod, numbers: &[u8]) -> (String, String) {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Self::Worker { reason, .. } => reason.explain(method, numbers),
            Self::Scf(message) => (
                "The SCF did not converge.".into(),
                format!(
                    "{}. Nothing was applied to the drawing.",
                    capitalized(message.trim_end_matches('.'))
                ),
            ),
            Self::Element { z, by } => {
                let symbol = symbol(*z);
                let by = by.unwrap_or(method);
                let title = match numbers.iter().position(|n| n == z) {
                    Some(index) => format!(
                        "Atom {} is {symbol} (Z = {z}). {} has no parameters for it.",
                        index + 1,
                        by.label()
                    ),
                    None => format!("{} has no parameters for {symbol} (Z = {z}).", by.label()),
                };
                let detail = match (method, by) {
                    (XtbMethod::GXtb, XtbMethod::Gfn2Xtb) => {
                        "g-xTB in solvent uses GFN2-xTB for the solvation energy; gas-phase g-xTB covers this element."
                    }
                    (_, XtbMethod::Gfn2Xtb) => {
                        "GFN2-xTB covers elements up to radon (Z = 86); g-xTB and GFN-FF go further."
                    }
                    _ => "Change or remove that atom to calculate.",
                };
                (title, detail.into())
            }
            Self::TooMany { count, limit } => (
                format!("This molecule has {count} atoms. The limit is {limit} atoms."),
                "Split the structure or calculate a fragment.".into(),
            ),
            Self::Crashed { .. } => (
                "The calculation stopped unexpectedly. Your drawing is safe.".into(),
                "Run again, or copy the details for a bug report.".into(),
            ),
            Self::AtomOverlap(message) | Self::Other(message) => {
                (capitalized(message), String::new())
            }
        }
    }
}

pub(super) fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

pub(crate) use reshiki::xtb_data::symbol;

/// Typed SCF overrides: accuracy, electronic temperature (K), maximum iterations.
pub(crate) type Scf = (Option<f64>, Option<f64>, Option<u32>);

/// The card's choices. Charge, unpaired electrons and the SCF fields hold
/// what was typed; an empty field means the drawing's value or the
/// method's default.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Settings {
    pub task: Task,
    pub method: XtbMethod,
    pub charge: String,
    pub unpaired: String,
    /// One of [`SOLVENTS`]; `None` is the gas phase.
    pub solvent: Option<&'static str>,
    pub hold_fixed: bool,
    pub tight: bool,
    /// Zero is Auto. The browser always uses one: see [`build_threads`].
    pub threads: u32,
    pub advanced: bool,
    pub accuracy: String,
    pub temperature: String,
    pub iterations: String,
    pub xtb68: bool,
    /// The molecule the typed values belong to: tab, file epoch, first atom.
    pub molecule: Option<[u64; 3]>,
    /// Per-run MLIP model override (None follows ★ default in Settings).
    pub mlip_model: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            task: Task::default(),
            method: XtbMethod::Gfn2Xtb,
            charge: String::new(),
            unpaired: String::new(),
            solvent: None,
            hold_fixed: false,
            tight: false,
            threads: 0,
            advanced: false,
            accuracy: String::new(),
            temperature: String::new(),
            iterations: String::new(),
            xtb68: false,
            molecule: None,
            mlip_model: None,
        }
    }
}

impl Settings {
    /// Typed charge and unpaired electrons belong to one molecule; another
    /// target starts again from its drawing.
    pub(crate) fn retarget(&mut self, molecule: Option<[u64; 3]>) {
        if self.molecule != molecule {
            self.molecule = molecule;
            self.charge.clear();
            self.unpaired.clear();
        }
    }

    /// The charge and unpaired electrons to use: typed values over the drawn ones.
    pub(crate) fn state(&self, drawn: (i32, u32)) -> Result<(i32, u32), &'static str> {
        let charge = match self.charge.trim() {
            "" => drawn.0,
            typed => typed
                .replace('−', "-")
                .parse()
                .map_err(|_| "Charge must be a whole number")?,
        };
        let unpaired = match self.unpaired.trim() {
            "" => drawn.1,
            typed => typed
                .parse()
                .map_err(|_| "Unpaired electrons must be a whole number from 0")?,
        };
        Ok((charge, unpaired))
    }

    /// The run these settings describe for a molecule drawn with `drawn`
    /// (charge, unpaired electrons); `typed` says whether the typed charge
    /// and unpaired electrons belong to it.
    pub(crate) fn config(
        &self,
        drawn: (i32, u32),
        typed: bool,
        fixed: Vec<u64>,
    ) -> Result<Config, &'static str> {
        let (charge, unpaired) = if typed { self.state(drawn)? } else { drawn };
        if !method::accepts_spin(self.method, unpaired) {
            return Err(CLOSED_SHELL);
        }
        let (accuracy, temperature_k, max_iterations) =
            method::scf_options(self.method, || self.scf())
                .transpose()?
                .unwrap_or_default();
        Ok(Config {
            task: self.task,
            method: self.method,
            charge,
            unpaired,
            solvent: self
                .solvent
                .filter(|_| method::supports_solvent(self.method)),
            xtb68: self.xtb68,
            accuracy,
            temperature_k,
            max_iterations,
            threads: self.threads(),
            tight: self.tight,
            fixed: if self.task == Task::Optimize {
                fixed
            } else {
                vec![]
            },
            mlip_model: self.mlip_model.clone(),
            mlip_electronic: reshiki::calculation_result::MlipElectronicOverride::FollowPreference,
        })
    }

    /// The typed SCF overrides: accuracy, electronic temperature (K) and
    /// maximum iterations. Empty fields are the method's defaults.
    pub(crate) fn scf(&self) -> Result<Scf, &'static str> {
        use reshiki_xtb_jobs::scf;
        fn typed<T: std::str::FromStr + PartialOrd>(
            text: &str,
            bounds: (std::ops::RangeInclusive<T>, &'static str),
        ) -> Result<Option<T>, &'static str> {
            match text.trim() {
                "" => Ok(None),
                text => {
                    let value = text.replace('−', "-").parse().map_err(|_| bounds.1)?;
                    scf::check(Some(value), bounds)
                }
            }
        }
        Ok((
            typed(&self.accuracy, scf::ACCURACY)?,
            typed(&self.temperature, scf::TEMPERATURE)?,
            typed(&self.iterations, scf::ITERATIONS)?,
        ))
    }

    pub(crate) fn threads(&self) -> u32 {
        build_threads(reshiki_xtb_jobs::threads(self.threads))
    }
}

/// The threads this build runs when asked for `count`: the browser's worker has one.
pub(super) fn build_threads(count: u32) -> u32 {
    if cfg!(target_arch = "wasm32") {
        1
    } else {
        count
    }
}

pub(crate) use reshiki::reactions::review::electrons;

/// Hill formula of atomic numbers, e.g. "C8H10N4O2".
pub(crate) fn formula(numbers: &[u8]) -> String {
    let mut counts = std::collections::BTreeMap::<&str, usize>::new();
    for &z in numbers {
        *counts.entry(symbol(z)).or_default() += 1;
    }
    let carbon = counts.contains_key("C");
    let mut text = String::new();
    let mut push = |symbol: &str, count: usize| {
        text.push_str(symbol);
        if count > 1 {
            text.push_str(&count.to_string());
        }
    };
    if carbon {
        for symbol in ["C", "H"] {
            if let Some(count) = counts.remove(symbol) {
                push(symbol, count);
            }
        }
    }
    for (symbol, count) in counts {
        push(symbol, count);
    }
    text
}

/// [`formula`] as shown in the app, with subscript counts: "C₈H₁₀N₄O₂".
pub(crate) fn display_formula(numbers: &[u8]) -> String {
    reshiki::xtb_data::species::display_formula(&formula(numbers))
}

/// "−2.1 × 10⁻⁵", with a real minus sign, never broken across lines.
pub(crate) fn scientific(value: f64) -> String {
    if value == 0.0 || !value.is_finite() {
        return "0".into();
    }
    let exponent = value.abs().log10().floor() as i32;
    let mut mantissa = value / 10f64.powi(exponent);
    let mut exponent = exponent;
    if (mantissa.abs() * 10.).round() >= 100. {
        mantissa /= 10.;
        exponent += 1;
    }
    let superscript: String = exponent
        .to_string()
        .chars()
        .map(|c| match c {
            // Superscript minus.
            '-' => '\u{207B}',
            digit => digit
                .to_digit(10)
                .and_then(|d| "⁰¹²³⁴⁵⁶⁷⁸⁹".chars().nth(d as usize))
                .unwrap_or(digit),
        })
        .collect();
    format!("{:.1}\u{a0}×\u{a0}10{superscript}", mantissa).replace('-', "−")
}

/// Signed decimal with a real minus sign.
pub(crate) fn signed(value: f64, places: usize) -> String {
    format!("{value:.places$}").replace('-', "−")
}

/// A unit as shown, held together by a word joiner after its slash
/// ("kcal/mol", "Eh/bohr").
pub(crate) fn unit(label: &str) -> String {
    label.replace('/', "/\u{2060}")
}

/// `value` and its [`unit`] as one unbreakable quantity, "0.8 kcal/mol".
pub(crate) fn quantity(value: impl std::fmt::Display, label: &str) -> String {
    format!("{value}\u{a0}{}", unit(label))
}

/// A relative energy in `unit`, as one [`quantity`].
pub(crate) fn energy(unit: crate::appearance::EnergyUnit, kcal: f64) -> String {
    quantity(unit.number(kcal), unit.label())
}

/// A method or orbital name as shown, its words never parted: a word hyphen
/// holds ("GFN2‑xTB"), σ, π or n keeps its atoms and count ("σ C1–C2",
/// "n O3 (2)") and a bond dash its ends; a minus before a digit stays a
/// minus. Copied, saved and spoken text stays plain.
pub(crate) fn unbroken(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 8);
    let mut chars = name.chars().peekable();
    while let Some(c) = chars.next() {
        let word_start = out.is_empty() || out.ends_with(' ');
        match c {
            '-' if chars.peek().is_some_and(char::is_ascii_alphabetic) => out.push('\u{2011}'),
            '–' => out.extend(['\u{2060}', c, '\u{2060}']),
            ' ' if chars.peek() == Some(&'(') => out.push('\u{a0}'),
            'σ' | 'π' | 'n' if word_start && chars.next_if_eq(&' ').is_some() => {
                out.extend([c, '\u{a0}']);
            }
            _ => out.push(c),
        }
    }
    out
}

/// What has arrived from a running job.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Progress {
    /// Energy of each accepted optimizer step, from step 0.
    pub energies: Vec<f64>,
    pub hessian: bool,
}

impl Progress {
    /// Add `energies` starting at step `first`; a repeated step replaces the old one.
    pub(crate) fn push(&mut self, first: usize, energies: &[f64]) {
        self.energies.truncate(first);
        self.energies.extend_from_slice(energies);
    }

    pub(crate) fn step(&self) -> usize {
        self.energies.len().saturating_sub(1)
    }

    /// Energy change of each step after the first.
    pub(crate) fn deltas(&self) -> impl Iterator<Item = f64> + '_ {
        self.energies
            .iter()
            .zip(self.energies.iter().skip(1))
            .map(|(before, after)| after - before)
    }

    /// "Optimizing · step 12 · ΔE −2.1 × 10⁻⁵ Eh · 3.2 s", naming the active
    /// calculation engine (e.g. `"OrbMol-v2"` or `"xTB"`).
    pub(crate) fn line_for(&self, task: Task, engine: &str, seconds: f64) -> String {
        let time = format!("{seconds:.1} s");
        match task {
            Task::Energy => format!("Computing energy · {time}"),
            Task::Frequencies => format!("Computing frequencies · {time}"),
            Task::Conformers => format!("Searching conformers · {time}"),
            // The browser's worker reports nothing until it finishes.
            Task::Optimize if cfg!(target_arch = "wasm32") => format!("Optimizing · {time}"),
            Task::OptFreq if cfg!(target_arch = "wasm32") => {
                format!("Optimizing, then computing frequencies · {time}")
            }
            Task::OptFreq if self.hessian => format!("Computing frequencies · {time}"),
            Task::Optimize | Task::OptFreq => match self.deltas().last() {
                Some(delta) => format!(
                    "Optimizing · step {} · ΔE {} Eh · {time}",
                    self.step(),
                    scientific(delta)
                ),
                None if self.energies.is_empty() => format!("Starting {engine} · {time}"),
                None => format!("Optimizing · step 0 · {time}"),
            },
        }
    }
}

/// The finished result in one line: "E −5.070176 Eh · gap 14.01 eV · converged in 7 steps".
pub(crate) fn summary(
    energy: f64,
    gap_ev: Option<f64>,
    optimized: Option<(bool, usize)>,
    vibrations: Option<&qcdata::Vibrations>,
) -> String {
    let mut line = format!("E {} Eh", signed(energy, 6));
    if let Some(gap) = gap_ev {
        line.push_str(&format!(" · gap {gap:.2} eV"));
    }
    match optimized {
        Some((true, steps)) => line.push_str(&format!(
            " · converged in {steps} step{}",
            if steps == 1 { "" } else { "s" }
        )),
        Some((false, steps)) => line.push_str(&format!(" · not converged after {steps} steps")),
        None => {}
    }
    if let Some(vibrations) = vibrations {
        let imaginary = vibrations.imaginary_count();
        match imaginary {
            0 => {
                if let Some(lowest) = vibrations.frequencies_cm1.first() {
                    line.push_str(&format!(" · lowest {lowest:.0} cm⁻¹"));
                }
            }
            1 => line.push_str(" · 1 imaginary frequency"),
            n => line.push_str(&format!(" · {n} imaginary frequencies")),
        }
    }
    line
}

/// "C3" for the third frame atom, and the drawing's CIP code there.
pub(super) fn stereo_atom_name(
    doc: &Document,
    atoms: &[Option<u64>],
    id: u64,
) -> (String, Option<String>) {
    let index = atoms.iter().position(|a| *a == Some(id));
    let atom = doc.atom(id);
    let element = atom.map_or("?", |a| a.element.as_str());
    let label = index.map_or_else(|| element.to_owned(), |i| format!("{element}{}", i + 1));
    (label, atom.and_then(|a| a.cip_label.clone()))
}

/// How a stereo change reads in the warning card. `name` gives an atom's
/// label ("C3") and the drawing's CIP code, if any.
pub(crate) fn describe(
    change: &StereoChange,
    name: impl Fn(u64) -> (String, Option<String>),
) -> String {
    match change {
        StereoChange::Centre { atom, inverted } => {
            let (label, cip) = name(*atom);
            let after = match (cip.as_deref(), inverted) {
                (_, false) => "flat".to_owned(),
                (Some("R"), true) => "S".into(),
                (Some("S"), true) => "R".into(),
                (_, true) => "inverted".into(),
            };
            match cip {
                Some(cip) => {
                    format!("Optimization changed the configuration at {label} ({cip} → {after}).")
                }
                None => format!("Optimization changed the configuration at {label} ({after})."),
            }
        }
        StereoChange::DoubleBond { atoms } => {
            let (a, _) = name(atoms[0]);
            let (b, _) = name(atoms[1]);
            format!("Optimization changed the E/Z configuration of the {a}={b} double bond.")
        }
    }
}

#[cfg(test)]
mod tests;
