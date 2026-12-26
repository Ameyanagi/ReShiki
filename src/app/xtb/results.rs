//! The results palette's content, kept free of iced: the method line, the
//! Summary rows, the optimization steps, the log and file sizes, built from
//! a stored result and what this session still knows about its run.
use super::EnergyUnit;
use super::state::{
    Config, NEAR_DEGENERATE, SOLVENTS, Task as CardTask, capitalized, formula, quantity,
    scientific, signed, symbol, unbroken,
};
use crate::app::files::{nonblank, program_label};
use reshiki::qcdata;
pub(crate) use reshiki::qcdata::HARTREE_TO_EV as EV_PER_HARTREE;
use reshiki::qcdata::{
    Beta, CalcResult, Convergence, Frame, KCAL_PER_HARTREE, OrbitalSet, Orbitals, Settings, Source,
    Status, Task, XtbConventions,
};
use reshiki::xtb_data::species::display_formula;
pub(crate) use reshiki::xtb_data::xtb68;
use reshiki_xtb_jobs::OPTIMIZER_SEPARATOR;

mod methods;
pub(crate) use methods::methods_text;

pub(super) use reshiki::xtb_data::method_without_optimizer;

/// Shown under the xTB headline.
pub(crate) const LIMITATIONS: &str = "Semi-empirical: geometries good, frequencies approximate, orbitals qualitative (minimal basis).";

/// A result's method caveat for the results headline.
#[derive(Debug, PartialEq)]
pub(crate) enum Caveat {
    /// xTB's standing caveat, which waits behind the "i" badge.
    Standing(&'static str),
    /// Where an ML potential's properties came from, which stays in view.
    Provenance(String),
}

/// Method-appropriate caveat shown under the results headline.
pub(crate) fn limitations(result: &CalcResult) -> Caveat {
    if let Settings::Xtb(settings) = &result.settings
        && settings.method == qcdata::XtbMethod::Mlip
    {
        let note = match settings.mlip.as_ref().and_then(|m| m.electronic_properties) {
            Some(ep) => format!(
                "ML potential: energy, gradients, frequencies and IR are from the ML weights. Orbitals, Mulliken charges, dipole and bond orders are from single-point {} (ML energy kept).",
                ep.label()
            ),
            None => "ML potential: energy, gradients, frequencies and IR are from the ML weights (enable hybrid xTB in Settings for orbitals, Mulliken charges and bond orders).".into(),
        };
        #[cfg(not(target_arch = "wasm32"))]
        if settings
            .mlip
            .as_ref()
            .and_then(|m| m.weights_sha256.as_deref())
            .is_some_and(reshiki_mlip::catalog::is_omat_checkpoint)
        {
            return Caveat::Provenance(format!(
                "{note} Orb-v3 OMat energy is spin-independent. The reported multiplicity describes the input."
            ));
        }
        return Caveat::Provenance(note);
    }
    Caveat::Standing(LIMITATIONS)
}
/// The gap under which the electronic structure counts as near-degenerate.
const NEAR_DEGENERATE_EV: f64 = 0.1;
/// Debye per e·bohr.
const DEBYE_PER_E_BOHR: f64 = 2.541746473;
/// Bond orders listed from this order up: what the worker reports and a
/// saved file keeps.
pub(crate) const BOND_ORDER_MIN: f64 = reshiki::qcdata::LIGHT_BOND_ORDER_MIN;

/// The palette's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum View {
    Reaction,
    #[default]
    Summary,
    /// A conformer search's ranked conformers.
    Conformers,
    Path,
    Vibrations,
    UvVis,
    Steps,
    Orbitals,
    Log,
}

impl View {
    /// The tabs `result` has, in display order.
    pub(crate) fn available(result: &CalcResult) -> Vec<Self> {
        let mut views = Vec::new();
        if super::ts::is_ts(result) || super::ts::wh::is_scan(result) {
            views.push(Self::Path);
        }
        views.push(Self::Summary);
        if result.task == Task::Conformers {
            views.push(Self::Conformers);
        }
        if result.vibrations.is_some() {
            views.push(Self::Vibrations);
        }
        if !result.excited_states.is_empty() {
            views.push(Self::UvVis);
        }
        if result.task == Task::Optimize && energies(result).len() > 1 {
            views.push(Self::Steps);
        }
        if result
            .orbitals
            .as_ref()
            .is_some_and(|o| !o.alpha.energies_hartree.is_empty())
        {
            views.push(Self::Orbitals);
        }
        views.push(Self::Log);
        views
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Reaction => "Reaction",
            Self::Summary => "Summary",
            Self::Conformers => "Conformers",
            Self::Path => "Path",
            Self::Vibrations => "Vibrations",
            Self::UvVis => "UV-Vis",
            Self::Steps => "Steps",
            Self::Orbitals => "Orbitals",
            Self::Log => "Log",
        }
    }
}

pub(crate) use reshiki::xtb_data::RunInfo;
#[cfg(test)]
pub(crate) use reshiki_xtb_jobs::Evaluation;

/// "GFN2-xTB · axtb 0.2.0 · water (ALPB) · charge 0 · multiplicity 1 · 25 Nov 2026 14:03".
pub(crate) fn method_line(result: &CalcResult, frame: &Frame) -> String {
    let provenance = &result.provenance;
    let method = if super::ts::is_ts(result) {
        Some(super::ts::view::method_name(result))
    } else {
        provenance.method.as_deref().and_then(nonblank)
    };
    let program = program_label(&provenance.program, provenance.program_version.as_deref());
    if let Some(source) = imported_source(result) {
        // Copy table and Export carry the electronic state only here.
        return format!(
            "{source} · charge {} · multiplicity {}",
            signed(f64::from(frame.charge), 0),
            frame.multiplicity
        );
    }
    // Files from other programs may not name their method.
    let mut parts: Vec<String> = method
        .map(|method| method_without_optimizer(method).to_owned())
        .or_else(|| matches!(result.settings, Settings::Xtb(_)).then(|| "xTB".into()))
        .into_iter()
        .collect();
    parts.push(program);
    parts.push(solvent(result));
    if let Settings::Xtb(settings) = &result.settings {
        if let Some(mlip) = &settings.mlip {
            if let Some(backend) = &mlip.backend {
                parts.push(backend.clone());
            }
            if let Some(ep) = mlip.electronic_properties {
                parts.push(format!(
                    "orbitals & bond orders via {} (ML energy kept)",
                    ep.label()
                ));
            }
        }
        if settings.conventions == XtbConventions::Xtb68 {
            parts.push("xtb 6.8 compatible".into());
        }
        if let Some(kelvin) = settings.electronic_temperature_k {
            parts.push(format!("{kelvin} K"));
        }
    }
    parts.push(format!("charge {}", signed(f64::from(frame.charge), 0)));
    parts.push(format!("multiplicity {}", frame.multiplicity));
    // An odd core (GFN2's Ce) gives xTB's valence spin the other parity.
    if let Some(orbitals) = result
        .orbitals
        .as_ref()
        .filter(|orbitals| orbitals.core_electrons.iter().sum::<u32>() % 2 == 1)
    {
        let alpha: f64 = orbitals.alpha.occupations.iter().sum();
        let unpaired = match &orbitals.beta {
            Beta::Restricted => 0.,
            Beta::SameOrbitals { occupations } => alpha - occupations.iter().sum::<f64>(),
            Beta::Unrestricted(beta) => alpha - beta.occupations.iter().sum::<f64>(),
        }
        .round();
        let plural = if unpaired == 1. { "" } else { "s" };
        parts.push(format!(
            "{unpaired} unpaired valence electron{plural} (xTB)"
        ));
    }
    if let Some(finished) = finished_local(result) {
        parts.push(finished.format("%-d %b %Y %H:%M").to_string());
    }
    parts.join(" · ")
}

/// "Gaussian 09 · RB3LYP/6-31G · from CH2O_CO2.log" for a result read from a file.
fn imported_source(result: &CalcResult) -> Option<String> {
    let provenance = &result.provenance;
    let Source::Imported { file_name, .. } = &provenance.source else {
        return None;
    };
    let program = program_label(&provenance.program, provenance.program_version.as_deref());
    let method = provenance.method.as_deref().and_then(nonblank);
    let basis = provenance.basis.as_deref().and_then(nonblank);
    let level = match (method, basis) {
        (Some(method), Some(basis)) => Some(format!("{method}/{basis}")),
        (Some(level), None) | (None, Some(level)) => Some(level.to_owned()),
        (None, None) => None,
    };
    let from = format!("from {file_name}");
    let source = level
        .as_ref()
        .is_none_or(|level| !level.ends_with(&from))
        .then_some(from);
    Some(
        [Some(program), level, source]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · "),
    )
}

pub(in crate::app) fn title(name: Option<&str>) -> String {
    name.map_or_else(|| "Results".into(), |name| format!("Results · {name}"))
}

pub(super) fn single_reaction_title(title: &str) -> &str {
    title
        .split_once(" → ")
        .filter(|(left, right)| left == right)
        .map_or(title, |(side, _)| side)
}

pub(super) fn display_saved_reaction_title(title: &str, ends: [Option<&Frame>; 2]) -> String {
    let [reactant, product] = ends;
    let display_side = |side: &str, frame: Option<&Frame>| {
        let formulas = frame.map_or_else(Vec::new, |frame| {
            let mut formulas = endpoint_species_formulas(frame);
            formulas.push(super::state::formula(&frame.numbers));
            formulas
        });
        side.split(" + ")
            .map(|name| {
                let (coefficient, formula) = name
                    .split_once(' ')
                    .filter(|(count, _)| {
                        !count.is_empty() && count.bytes().all(|digit| digit.is_ascii_digit())
                    })
                    .map_or(("", name), |(count, formula)| {
                        (&name[..count.len() + 1], formula)
                    });
                if formulas.iter().any(|expected| expected == formula) {
                    format!("{coefficient}{}", display_formula(formula))
                } else {
                    name.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" + ")
    };
    if let Some((left, right)) = title.split_once(" → ") {
        let left = display_side(left, reactant);
        let right = display_side(right, product);
        if left == right {
            left
        } else {
            format!("{left} → {right}")
        }
    } else {
        display_side(title, reactant.or(product))
    }
}

fn endpoint_species_formulas(frame: &Frame) -> Vec<String> {
    // Search endpoints have at most MAX_TS_ATOMS. Legacy imports can store larger frames.
    if frame.numbers.len() > reshiki::qcdata::MAX_TS_ATOMS {
        return vec![];
    }
    let Some(bonds) = super::ts::thumbnails::bonds(frame) else {
        return vec![];
    };
    let mut parent: Vec<_> = (0..frame.numbers.len()).collect();
    let root = |parent: &[usize], mut i: usize| {
        while let Some(&next) = parent.get(i).filter(|&&next| next != i) {
            i = next;
        }
        i
    };
    for [a, b] in bonds {
        let a = root(&parent, a);
        let b = root(&parent, b);
        if let Some(parent) = parent.get_mut(b) {
            *parent = a;
        }
    }
    let mut species = std::collections::BTreeMap::<_, Vec<_>>::new();
    for (atom, &number) in frame.numbers.iter().enumerate() {
        species.entry(root(&parent, atom)).or_default().push(number);
    }
    species
        .into_values()
        .map(|numbers| super::state::formula(&numbers))
        .collect()
}

/// The outcome, method, medium and electronic state at a glance.
pub(crate) fn headline(result: &CalcResult, frame: &Frame) -> String {
    let outcome = match result.task {
        Task::Optimize => {
            let outcome = optimization_outcome(result);
            if result.vibrations.is_some() {
                format!("{outcome} + frequencies")
            } else {
                outcome
            }
        }
        Task::Energy if matches!(result.settings, Settings::Imported { .. }) => "Energy".into(),
        Task::Energy => "Single-point energy".into(),
        Task::Gradient => "Energy gradient".into(),
        Task::Hessian => "Frequencies".into(),
        Task::Conformers => {
            let kept = energies(result).len();
            let unit = if kept == 1 { "conformer" } else { "conformers" };
            format!("{kept} {unit} kept")
        }
        Task::FormingBondScan => "Orbitals along the path".into(),
        Task::TransitionState => {
            let view = super::ts::view::presentation(result, None);
            if view.reliable() {
                "Transition state found".into()
            } else {
                view.path_summary
                    .unwrap_or_else(|| "Transition-state search · no reliable saddle".into())
            }
        }
    };
    let (method, medium) = match &result.settings {
        Settings::Xtb(settings) => {
            let label = settings
                .mlip
                .as_ref()
                .map(|m| m.model_name.clone())
                .unwrap_or_else(|| settings.method.label().to_owned());
            let label = unbroken(&label);
            let medium = if settings.solvent.is_some() {
                format!("in {}", solvent(result))
            } else {
                "gas phase".into()
            };
            (label, medium)
        }
        // The program, level and file the numbers come from.
        Settings::Imported { .. } => (imported_source(result).unwrap_or_default(), String::new()),
    };
    let charge = match frame.charge {
        0 => "neutral".into(),
        1 => "cation".into(),
        -1 => "anion".into(),
        2 => "dication".into(),
        -2 => "dianion".into(),
        n => format!("charge {n:+}").replace('-', "−"),
    };
    let spin = match frame.multiplicity {
        1 => "singlet".into(),
        2 => "doublet".into(),
        3 => "triplet".into(),
        4 => "quartet".into(),
        5 => "quintet".into(),
        n => format!("multiplicity {n}"),
    };
    if medium.is_empty() {
        format!("{outcome} · {method} · {charge} {spin}")
    } else {
        format!("{outcome} · {method} · {medium} · {charge} {spin}")
    }
}

/// When the calculation finished, in the user's time zone.
pub(super) fn finished_local(result: &CalcResult) -> Option<chrono::DateTime<chrono::Local>> {
    let finished = result.run.as_ref()?.finished.as_deref()?;
    Some(
        chrono::DateTime::parse_from_rfc3339(finished)
            .ok()?
            .with_timezone(&chrono::Local),
    )
}

pub(super) fn previous_result(result: &CalcResult) -> String {
    let label = finished_local(result).map_or_else(
        || "Previous result".into(),
        |date| format!("Previous result ({})", date.format("%-d %b %Y")),
    );
    if super::ts::is_ts(result) {
        let structure = if super::ts::view::presentation(result, None).reliable() {
            "transition state"
        } else {
            "transition-state candidate"
        };
        format!(
            "{label} · {} {structure}",
            super::ts::view::method_name(result)
        )
    } else {
        label
    }
}

pub(super) fn solvent(result: &CalcResult) -> String {
    match &result.settings {
        Settings::Xtb(settings) => settings.solvent.as_ref().map_or_else(
            || "gas phase".into(),
            |s| {
                let model = solvent_model(s.model);
                match s.correction {
                    Some(_) => format!("{} ({model}, GFN2-xTB correction)", s.name),
                    None => format!("{} ({model})", s.name),
                }
            },
        ),
        Settings::Imported { .. } => "imported".into(),
    }
}

fn solvent_model(model: qcdata::SolventModel) -> &'static str {
    match model {
        qcdata::SolventModel::Alpb => "ALPB",
        qcdata::SolventModel::Gbsa => "GBSA",
    }
}

/// The energy of each optimization step, the start included, or of each
/// kept conformer, the lowest first.
pub(crate) fn energies(result: &CalcResult) -> &[f64] {
    result
        .trajectory
        .as_ref()
        .filter(|_| matches!(result.task, Task::Optimize | Task::Conformers))
        .map_or(&[], |path| path.energies_hartree.as_slice())
}

fn optimization_outcome(result: &CalcResult) -> String {
    let count = energies(result).len();
    let converged = result.status == Status::Converged;
    if count == 0 && matches!(result.settings, Settings::Imported { .. }) {
        return if converged {
            "Converged"
        } else {
            "Optimization"
        }
        .into();
    }
    let steps = count.saturating_sub(1);
    let unit = if steps == 1 { "step" } else { "steps" };
    if converged {
        format!("Converged in {steps} {unit}")
    } else {
        format!("Not converged after {steps} {unit}")
    }
}

/// Step `step`'s geometry in Å. The file keeps only the first and the last
/// (the input and the result frame); the others exist while the full
/// result is in memory.
pub(crate) fn step_positions(
    result: &CalcResult,
    step: usize,
    input: &Frame,
    output: &Frame,
) -> Option<Vec<[f64; 3]>> {
    let count = energies(result).len();
    let atoms = output.numbers.len();
    let path = result.trajectory.as_ref()?;
    // A conformer is never the input or the result frame by position.
    if result.task == Task::Conformers {
        return path.frame(step).map(|frame| frame.positions_angstrom);
    }
    if path.positions_angstrom.len() == count * atoms * 3 {
        let block = path
            .positions_angstrom
            .get(step * atoms * 3..(step + 1) * atoms * 3)?;
        return Some(block.as_chunks::<3>().0.to_vec());
    }
    if step == 0 {
        Some(input.positions_angstrom.clone())
    } else if step + 1 == count {
        Some(output.positions_angstrom.clone())
    } else {
        None
    }
}

/// A Summary row: numbers right-align under each other, prose reads from
/// the left, and a conversion such as "49.02 kcal/mol" sits quietly below.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SummaryRow {
    pub label: String,
    /// The label copying and saving use, where the table's is shortened.
    pub full_label: Option<&'static str>,
    pub value: String,
    pub secondary: Option<String>,
    pub numeric: bool,
}

impl SummaryRow {
    fn number(label: impl Into<String>, value: String) -> Self {
        Self {
            label: label.into(),
            full_label: None,
            value,
            secondary: None,
            numeric: true,
        }
    }

    fn text(label: impl Into<String>, value: String) -> Self {
        Self {
            numeric: false,
            ..Self::number(label, value)
        }
    }

    /// "value (secondary)", plain, for copying and saving.
    pub(crate) fn joined(&self) -> String {
        match &self.secondary {
            Some(secondary) => format!("{} ({secondary})", self.value),
            None => self.value.clone(),
        }
        .replace('\u{a0}', " ")
        .replace('\u{2060}', "")
        .replace('\u{2011}', "-")
    }
}

/// Energy, gap and dipole, when reported.
pub(super) fn key_numbers(result: &CalcResult, info: Option<&RunInfo>) -> Vec<SummaryRow> {
    let mut numbers = Vec::new();
    if let Some(energy) = result.energy_hartree {
        numbers.push(SummaryRow {
            full_label: Some("Total energy"),
            ..SummaryRow::number("Energy", quantity(signed(energy, 6), "Eh"))
        });
    }
    if let Some(gap) = gap_ev(result, info) {
        numbers.push(SummaryRow {
            full_label: Some("HOMO–LUMO gap"),
            ..SummaryRow::number("Gap", quantity(format_args!("{gap:.2}"), "eV"))
        });
    }
    if let Some(dipole) = result.dipole_e_bohr {
        let debye = dipole.iter().map(|x| x * x).sum::<f64>().sqrt() * DEBYE_PER_E_BOHR;
        numbers.push(SummaryRow::number(
            "Dipole",
            quantity(format_args!("{debye:.2}"), "D"),
        ));
    }
    numbers
}

/// The complete table for copying and saving.
pub(crate) fn summary_rows(
    result: &CalcResult,
    input: &Frame,
    output: &Frame,
    info: Option<&RunInfo>,
) -> Vec<(String, String)> {
    let mut rows: Vec<_> = key_numbers(result, info)
        .into_iter()
        .chain(summary_grid_rows(result, input, output))
        .map(|row| {
            let label = row.full_label.map_or_else(|| row.label.clone(), Into::into);
            (label, row.joined())
        })
        .collect();
    if let Some(run) = result.run.as_ref().filter(|run| run.seconds > 0.) {
        rows.push((
            "Run time".into(),
            format!(
                "{:.1} s · {} {}",
                run.seconds,
                run.scf_iterations.len(),
                if matches!(&result.settings, Settings::Xtb(s) if !super::state::electronic(s.method)) {
                    "calculations"
                } else {
                    "SCF calculations"
                }
            ),
        ));
    }
    rows
}

/// The Summary grid, below the key numbers.
pub(super) fn summary_grid_rows(
    result: &CalcResult,
    input: &Frame,
    output: &Frame,
) -> Vec<SummaryRow> {
    grid_with_warning(
        result,
        input,
        output,
        structure_warning(result, input, output),
    )
}

pub(super) fn grid_with_warning(
    result: &CalcResult,
    input: &Frame,
    output: &Frame,
    warning: Option<String>,
) -> Vec<SummaryRow> {
    let mut rows = Vec::new();
    if let Some(charges) = result.charges.first() {
        let values = &charges.values;
        let text = if values.len() <= 4 {
            values
                .iter()
                .zip(&output.numbers)
                .map(|(q, &z)| format!("{} {}", symbol(z), signed_charge(*q, 3)))
                .collect::<Vec<_>>()
                .join(" · ")
        } else {
            let (low, high) = values
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &q| {
                    (lo.min(q), hi.max(q))
                });
            format!("{} to {}", signed_charge(low, 3), signed_charge(high, 3))
        };
        let scheme = match &charges.scheme {
            qcdata::ChargeScheme::Mulliken => "Mulliken",
            qcdata::ChargeScheme::Eeq => "EEQ",
            qcdata::ChargeScheme::Cm5 => "CM5",
            qcdata::ChargeScheme::Hirshfeld => "Hirshfeld",
            qcdata::ChargeScheme::Loewdin => "Löwdin",
            qcdata::ChargeScheme::Other(name) => name,
        };
        rows.push(SummaryRow::text("Charges", format!("{text} ({scheme})")));
    }
    if result.task == Task::Optimize {
        let mut outcome = optimization_outcome(result).to_ascii_lowercase();
        if outcome == "optimization" {
            outcome = "step count unavailable".into();
        }
        if let Some(rmsd) = rmsd(&input.positions_angstrom, &output.positions_angstrom) {
            outcome.push_str(&format!("\u{00a0}· RMSD from start {rmsd:.2} Å"));
        }
        rows.push(SummaryRow::text("Optimization", outcome));
        if let Some(warning) = warning {
            rows.push(SummaryRow::text("Connectivity", warning));
        }
    }
    if result.task == Task::Conformers {
        let kept = energies(result).len();
        let mut text = format!(
            "{kept} kept\u{00a0}· the lowest is shown here{}",
            match &result.status {
                Status::NotConverged { reason } => format!("\u{00a0}· {reason}"),
                _ => String::new(),
            }
        );
        if kept > 1 {
            text.push_str("\u{00a0}· see the Conformers tab");
        }
        rows.push(SummaryRow::text("Conformers", text));
    }
    let gradient = &result.gradient_hartree_per_bohr;
    if !gradient.is_empty() {
        let rms = (gradient.iter().map(|g| g * g).sum::<f64>() / gradient.len() as f64).sqrt();
        rows.push(SummaryRow::number(
            "RMS gradient",
            quantity(scientific(rms), "Eh/bohr"),
        ));
    }
    if let Some(vibrations) = &result.vibrations {
        let frequencies = &vibrations.frequencies_cm1;
        let imaginary = vibrations.imaginary_count();
        let lowest_real = frequencies.get(imaginary);
        let summary = if let Some(&lowest) = frequencies.first().filter(|&&f| f < 0.0) {
            let mut text = format!("{imaginary} imaginary ({}i cm⁻¹)", signed(lowest, 0));
            if let Some(real) = lowest_real {
                text.push_str(&format!("\u{00a0}· lowest real {real:.0} cm⁻¹"));
            }
            text
        } else if let Some(real) = lowest_real {
            format!("lowest {real:.0} cm⁻¹")
        } else {
            "No vibrational modes".into()
        };
        rows.push(SummaryRow::text("Frequencies", summary));
    }
    if let Some(thermo) = &result.thermo {
        let zpve = thermo.zero_point_energy_hartree;
        rows.push(SummaryRow {
            secondary: Some(quantity(signed(zpve * KCAL_PER_HARTREE, 2), "kcal/mol")),
            ..SummaryRow::number("ZPVE", quantity(signed(zpve, 6), "Eh"))
        });
        if let Some(energy) = result.energy_hartree {
            for (symbol, correction) in [
                ("H", thermo.enthalpy_correction_hartree),
                ("G", thermo.gibbs_correction_hartree),
            ] {
                rows.push(SummaryRow::number(
                    format!("{symbol} ({:.2} K)", thermo.temperature_k),
                    quantity(signed(energy + correction, 6), "Eh"),
                ));
            }
        }
        if let Some(group) = &thermo.point_group {
            rows.push(SummaryRow::text(
                "Point group",
                point_group(group, result, output.numbers.len()),
            ));
        }
    }
    rows.push(SummaryRow::text(
        "Molecule",
        format!(
            "{}\u{00a0}· {} atoms",
            super::state::display_formula(&output.numbers),
            output.numbers.len()
        ),
    ));
    rows
}

/// "C₂v", "D∞h": the engine's label as chemists write it.
pub(crate) fn point_group(group: &str, result: &CalcResult, atoms: usize) -> String {
    // The bundled axtb driver skips point-group detection above 200 atoms.
    if atoms > 200 && result.provenance.program == "axtb" && group.eq_ignore_ascii_case("C1") {
        return "C₁ (assumed)".into();
    }
    match group.to_ascii_lowercase().as_str() {
        "cinfv" | "c∞v" => "C∞v".into(),
        "dinfh" | "d∞h" => "D∞h".into(),
        _ => display_formula(&capitalized(group)),
    }
}

/// The near-degenerate warning, when the gap calls for it.
pub(crate) fn warning(result: &CalcResult, info: Option<&RunInfo>) -> Option<&'static str> {
    (info.is_some_and(|info| info.near_degenerate)
        || gap_ev(result, info).is_some_and(|gap| gap < NEAR_DEGENERATE_EV))
    .then_some(NEAR_DEGENERATE)
}

/// Observed connectivity changes remain relevant when the optimizer converged,
/// and can be reconstructed after reopening a light result from its two frames.
pub(crate) fn structure_warning(
    result: &CalcResult,
    input: &Frame,
    output: &Frame,
) -> Option<String> {
    (result.task == Task::Optimize)
        .then(|| qcdata::hydride_bridge_changes(input, output))
        .flatten()
        .map(qcdata::HydrideBridgeChanges::warning)
}

/// A partial charge with a sign, except when it rounds to zero.
pub(super) fn signed_charge(value: f64, places: usize) -> String {
    if value.abs() < 0.5 * 10_f64.powi(-(places as i32)) {
        format!("{:.*}", places, 0.)
    } else {
        format!("{value:+.places$}").replace('-', "−")
    }
}

/// The HOMO–LUMO gap in eV from the stored orbital levels, else from this
/// session's run.
pub(crate) fn gap_ev(result: &CalcResult, info: Option<&RunInfo>) -> Option<f64> {
    // The worker's own value while this session knows it, absence included.
    match info {
        Some(info) => info.gap_ev,
        None => gap_hartree(result).map(|gap| gap * EV_PER_HARTREE),
    }
}

/// The occupied count of the alpha spectrum (half the electrons, rounded
/// up, for restricted levels); thermal smearing does not move it.
fn alpha_electrons(orbitals: &Orbitals) -> Option<usize> {
    let set = &orbitals.alpha;
    let total = filled(set, &set.occupations)?;
    Some(match orbitals.beta {
        Beta::Restricted => total.div_ceil(2),
        _ => total,
    })
}

fn filled(set: &OrbitalSet, occupations: &[f64]) -> Option<usize> {
    (occupations.len() == set.energies_hartree.len())
        .then(|| occupations.iter().sum::<f64>().round() as usize)
}

/// LUMO − HOMO (Eh) as the engine reports it: the alpha frontier, except
/// that unrestricted g-xTB in its own conventions takes the highest
/// occupied and lowest empty level of either spin.
fn gap_hartree(result: &CalcResult) -> Option<f64> {
    let orbitals = result.orbitals.as_ref()?;
    let alpha = &orbitals.alpha.energies_hartree;
    let n = alpha_electrons(orbitals)?;
    match &orbitals.beta {
        Beta::Unrestricted(beta) if !xtb68(result) => {
            let m = filled(beta, &beta.occupations)?;
            let both = |levels: &[f64], k: usize| k > 0 && k < levels.len();
            if !both(alpha, n) && !both(&beta.energies_hartree, m) {
                return None;
            }
            let levels = &beta.energies_hartree;
            let homo = [
                n.checked_sub(1).and_then(|i| alpha.get(i)),
                m.checked_sub(1).and_then(|i| levels.get(i)),
            ];
            let lumo = [alpha.get(n), levels.get(m)];
            let homo = homo.into_iter().flatten().copied().reduce(f64::max)?;
            let lumo = lumo.into_iter().flatten().copied().reduce(f64::min)?;
            Some(lumo - homo)
        }
        _ => Some(alpha.get(n)? - alpha.get(n.checked_sub(1)?)?),
    }
}

/// Orbital levels around the gap, "HOMO−2" … "LUMO+2", in eV, highest
/// first. Open shells list the alpha spin, marked "α".
pub(crate) fn levels(result: &CalcResult) -> Vec<(String, f64)> {
    let Some(orbitals) = result.orbitals.as_ref() else {
        return vec![];
    };
    let Some(n) = alpha_electrons(orbitals) else {
        return vec![];
    };
    let spin = if matches!(orbitals.beta, Beta::Restricted) {
        ""
    } else {
        "α "
    };
    let mut rows = around(&orbitals.alpha.energies_hartree, n, spin);
    if let Beta::Unrestricted(beta) = &orbitals.beta
        && let Some(n) = filled(beta, &beta.occupations)
    {
        rows.extend(around(&beta.energies_hartree, n, "β "));
    }
    rows
}

/// HOMO−2 … LUMO+2 of one spectrum with `n` occupied levels, highest
/// first, names prefixed by `spin`. An empty spin starts at its LUMO.
fn around(levels: &[f64], n: usize, spin: &str) -> Vec<(String, f64)> {
    let name = |index: usize| match index.checked_sub(n) {
        None if index + 1 == n => format!("{spin}HOMO"),
        None => format!("{spin}HOMO−{}", n - 1 - index),
        Some(0) => format!("{spin}LUMO"),
        Some(above) => format!("{spin}LUMO+{above}"),
    };
    let shown = n.saturating_sub(3)..=n + 2;
    let mut rows: Vec<_> = (levels.iter().enumerate())
        .filter(|(index, _)| shown.contains(index))
        .map(|(index, energy)| (name(index), energy * EV_PER_HARTREE))
        .collect();
    rows.reverse();
    rows
}

/// A stored result's settings, to calculate it again.
/// `None` when the card cannot reproduce it: imported results, other
/// tasks, GBSA or a solvent the card does not list.
pub(crate) fn config(
    result: &qcdata::CalcResult,
    frame: &qcdata::Frame,
    atoms: &[Option<u64>],
    threads: u32,
) -> Option<Config> {
    config_for(result, frame, atoms, threads, None)
}

/// Use the stored electronic settings for a new task, or repeat the original task.
pub(super) fn config_for(
    result: &qcdata::CalcResult,
    frame: &qcdata::Frame,
    atoms: &[Option<u64>],
    threads: u32,
    requested_task: Option<CardTask>,
) -> Option<Config> {
    let qcdata::Settings::Xtb(settings) = &result.settings else {
        return None;
    };
    let task = match result.task {
        qcdata::Task::Optimize if result.vibrations.is_some() => CardTask::OptFreq,
        qcdata::Task::Optimize => CardTask::Optimize,
        qcdata::Task::Hessian => CardTask::Frequencies,
        qcdata::Task::Energy => CardTask::Energy,
        qcdata::Task::Conformers => CardTask::Conformers,
        qcdata::Task::TransitionState => requested_task?,
        _ => return None,
    };
    // Settings the card cannot send: a retry ladder, GFN-FF fragment
    // charges other than the default (the whole charge on the first
    // fragment, which the worker saves resolved), another solvation state.
    let topology = settings
        .gfnff
        .as_ref()
        .is_some_and(|gfnff| gfnff.fragment_charges.iter().skip(1).any(|&q| q != 0));
    if !settings.scf_retries.is_empty() || topology {
        return None;
    }
    let solvent = match &settings.solvent {
        None => None,
        Some(s) if s.model == qcdata::SolventModel::Alpb && s.state == Default::default() => Some(
            SOLVENTS
                .into_iter()
                .find(|name| name.eq_ignore_ascii_case(&s.name))?,
        ),
        Some(_) => return None,
    };
    Some(Config {
        task: requested_task.unwrap_or(task),
        method: settings.method,
        charge: frame.charge,
        unpaired: frame.multiplicity.saturating_sub(1),
        solvent,
        xtb68: settings.conventions == qcdata::XtbConventions::Xtb68,
        accuracy: settings.accuracy,
        temperature_k: settings.electronic_temperature_k,
        max_iterations: settings.max_iterations,
        threads: settings.threads.unwrap_or(threads),
        tight: settings.convergence == Some(Convergence::Tight),
        fixed: settings
            .fixed_atoms
            .iter()
            .filter_map(|&index| atoms.get(index as usize).copied().flatten())
            .collect(),
        mlip_model: settings.mlip.as_ref().map(|m| m.model_id.clone()),
        mlip_electronic: match settings.mlip.as_ref() {
            Some(m) => match m.electronic_properties {
                Some(ep) => reshiki::calculation_result::MlipElectronicOverride::Method(ep),
                None => reshiki::calculation_result::MlipElectronicOverride::Disabled,
            },
            None => reshiki::calculation_result::MlipElectronicOverride::FollowPreference,
        },
    })
}

/// The Summary's bond orders, preserving the frame indices for row hover.
pub(super) fn displayed_bond_orders(
    result: &CalcResult,
) -> impl Iterator<Item = &qcdata::BondOrder> {
    result
        .bond_orders
        .iter()
        .filter(|bond| bond.order >= BOND_ORDER_MIN)
}

/// "C1–O2" with "1.92": each stored bond order, in the frame's atom order.
pub(crate) fn bond_orders(result: &CalcResult, frame: &Frame) -> Vec<(String, String)> {
    let atom = |index: u32| {
        let z = frame.numbers.get(index as usize).copied().unwrap_or(0);
        format!("{}{}", symbol(z), index + 1)
    };
    displayed_bond_orders(result)
        .map(|bond| {
            (
                format!("{}–{}", atom(bond.a), atom(bond.b)),
                format!("{:.2}", bond.order),
            )
        })
        .collect()
}

/// Copy table and Export…: tab-separated, with a header row.
pub(crate) fn tsv(method: &str, rows: &[(String, String)]) -> String {
    let mut text = format!("# {method}\nQuantity\tValue\n");
    for (label, value) in rows {
        text.push_str(&format!("{label}\t{value}\n"));
    }
    text
}

/// Whether the stored quasi-RRHO cutoffs are xtb's defaults.
pub(super) fn thermo_defaults(thermo: &qcdata::Thermo) -> bool {
    thermo.rotor_cutoff_cm1 == 50. && thermo.imaginary_cutoff_cm1 == 20.
}

/// The Log tab: settings, then each SCF the worker ran, then the result.
#[cfg(test)]
pub(crate) fn log(
    result: &CalcResult,
    frame: &Frame,
    info: Option<&RunInfo>,
    method: &str,
) -> String {
    log_with_ts(
        result,
        structure_warning(result, frame, frame),
        frame,
        info,
        method,
        None,
        EnergyUnit::default(),
    )
}

pub(super) fn log_with_ts(
    result: &CalcResult,
    warning: Option<String>,
    frame: &Frame,
    info: Option<&RunInfo>,
    method: &str,
    session: Option<&super::ts::Session>,
    unit: EnergyUnit,
) -> String {
    let mut lines = vec![method.to_owned()];
    match &result.provenance.source {
        Source::Calculated { engine_revision } => {
            lines.push(format!("engine revision {engine_revision}"));
            if let Some((_, optimizers)) = result
                .provenance
                .method
                .as_deref()
                .and_then(|method| method.split_once(OPTIMIZER_SEPARATOR))
            {
                lines.push(format!("optimizer {optimizers}"));
            }
        }
        Source::Imported { .. } => {
            let provenance = &result.provenance;
            if let Some(version) = &provenance.program_version {
                lines.push(format!("{} {version}", provenance.program));
            }
            lines.push(format!(
                "charge {} · multiplicity {}",
                signed(f64::from(frame.charge), 0),
                frame.multiplicity
            ));
        }
    }
    lines.push(format!(
        "{} · {} atoms · {} electrons",
        formula(&frame.numbers),
        frame.numbers.len(),
        frame.numbers.iter().map(|&z| i64::from(z)).sum::<i64>() - i64::from(frame.charge)
    ));
    let task = match result.task {
        Task::Optimize if result.vibrations.is_some() => "opt+freq",
        Task::Optimize => "optimize",
        Task::Hessian => "frequencies",
        Task::Energy => "energy",
        Task::Conformers => "conformer search",
        Task::FormingBondScan => "orbitals along the path",
        Task::TransitionState => "transition-state search",
        _ => "other",
    };
    let mut task_line = format!("task {task}");
    if let Settings::Xtb(settings) = &result.settings {
        let scf: Vec<String> = [
            settings.accuracy.map(|a| format!("SCF accuracy {a}")),
            settings
                .max_iterations
                .map(|n| format!("max {n} SCF iterations")),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !scf.is_empty() {
            lines.push(scf.join(" · "));
        }
        if let Some(threads) = settings.threads {
            task_line.push_str(&format!(" · {threads} threads"));
        }
        if result.task == Task::Optimize {
            // Files from before it was recorded say nothing rather than Normal.
            task_line.push_str(match settings.convergence {
                Some(Convergence::Tight) => " · tight convergence",
                Some(Convergence::Normal) => " · normal convergence",
                None => "",
            });
            if !settings.fixed_atoms.is_empty() {
                task_line.push_str(&format!(
                    " · {} atoms held fixed",
                    settings.fixed_atoms.len()
                ));
            }
        }
    }
    lines.push(task_line);
    if let Some(info) = info.filter(|info| !info.numerics.is_empty()) {
        lines.push(format!("numerics {}", info.numerics));
    }
    let search = super::ts::view::search_log(result, session, unit);
    if !search.is_empty() {
        lines.push(String::new());
        lines.push(search);
    }
    lines.push(String::new());
    if let Some(info) = info {
        lines.push(" calc        energy (Eh)    SCF iterations    time (s)".into());
        for (index, e) in info.evaluations.iter().enumerate() {
            lines.push(format!(
                "{:>5}  {:>17.8}  {:>16}  {:>10.3}",
                index + 1,
                e.energy,
                e.scf_iterations,
                e.seconds
            ));
        }
    } else if let Some(run) = &result.run {
        lines.push(" calc    SCF iterations".into());
        for (index, iterations) in run.scf_iterations.iter().enumerate() {
            lines.push(format!("{:>5}    {iterations:>14}", index + 1));
        }
        lines.push(format!("run time {:.1} s", run.seconds));
    } else {
        lines.push("SCF details were not saved with this result; recalculate to see them.".into());
    }
    lines.push(String::new());
    if let Some(energy) = result.energy_hartree {
        lines.push(format!("total energy    {energy:.8} Eh"));
    }
    if let Some(gap) = gap_ev(result, info) {
        lines.push(format!("HOMO-LUMO gap   {gap:.4} eV"));
    }
    if result.task == Task::Optimize {
        lines.push(match &result.status {
            Status::Converged => format!(
                "optimization {}",
                optimization_outcome(result).to_ascii_lowercase()
            ),
            Status::NotConverged { reason } => format!("optimization not converged: {reason}"),
            Status::Failed { reason } => format!("failed: {reason}"),
        });
        if let Some(warning) = warning {
            lines.push(warning);
        }
    }
    if let Some(vibrations) = &result.vibrations {
        lines.push("frequencies (cm⁻¹)".into());
        for chunk in vibrations.frequencies_cm1.chunks(6) {
            lines.push(
                chunk
                    .iter()
                    .map(|f| format!("{f:8.2}"))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        lines.push(format!("imaginary modes {}", vibrations.imaginary_count()));
    }
    if let Some(thermo) = &result.thermo {
        lines.push(format!("ZPVE  {:.6} Eh", thermo.zero_point_energy_hartree));
        if let Some(energy) = result.energy_hartree {
            lines.push(format!(
                "H(T)  {:.6} Eh",
                energy + thermo.enthalpy_correction_hartree
            ));
        }
        lines.push(format!("S  {:.8} Eh/K", thermo.entropy_hartree_per_k));
        if let Some(energy) = result.energy_hartree {
            lines.push(format!(
                "G(T)  {:.6} Eh",
                energy + thermo.gibbs_correction_hartree
            ));
        }
        if let Some(group) = &thermo.point_group {
            lines.push(format!(
                "point group {}",
                point_group(group, result, frame.numbers.len())
            ));
        }
        lines.push(format!(
            "thermochemistry: quasi-RRHO (Grimme 2012), free-rotor interpolation below {} cm⁻¹, imaginary modes above −{} cm⁻¹ inverted{}, T {:.2} K, p {} Pa",
            thermo.rotor_cutoff_cm1,
            thermo.imaginary_cutoff_cm1.abs(),
            if thermo_defaults(thermo) { " (xtb's defaults)" } else { "" },
            thermo.temperature_k,
            thermo.pressure_pa,
        ));
    }
    lines.join("\n")
}

/// RMSD in Å over every atom of two geometries in the same atom order,
/// after the best superposition. The browser build, which has no optimizer
/// crate, leaves it out.
pub(crate) fn rmsd(a: &[[f64; 3]], b: &[[f64; 3]]) -> Option<f64> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    #[cfg(target_arch = "wasm32")]
    return None;
    #[cfg(not(target_arch = "wasm32"))]
    {
        use reshiki_optimize::conformers::{Topology, rmsd};
        // Every atom counts as heavy, and the one mapping kept is the identity.
        let topology = Topology::new(vec![6; a.len()], vec![]).ok()?;
        rmsd(&topology, &topology.automorphisms(1), a, b).ok()
    }
}

/// "84 KB", "1.4 MB": decimal units, as file browsers show them.
pub(crate) fn size(bytes: usize) -> String {
    if bytes < 1_000_000 {
        format!("{} KB", bytes.div_ceil(1000).max(1))
    } else {
        format!("{:.1} MB", bytes as f64 / 1e6)
    }
}

#[cfg(test)]
mod tests;
