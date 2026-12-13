//! Gaussian 16 input: Link 0 lines, the route, and one molecule section per structure.
use std::{borrow::Cow, fmt::Write};

use super::metal_basis::{
    Ecp, MetalBasis, common_basis_coverage, is_def2_basis, is_metal_basis_element, lanl2dz_covers,
    past_krypton, symbols, unique_elements,
};
use super::solvation::{gaussian_route_has_keyword, gaussian_route_items};
use super::{
    Dispersion, Error, Frame, Job, Method, Program, Settings, metal_elements, single_line,
    write_atoms,
};

pub(super) fn write(
    settings: &Settings,
    frame: &Frame,
    endpoints: Option<(&Frame, &Frame)>,
    method: &Method,
    (title, header): (&str, Option<&str>),
    stem: &str,
    refinement: Option<(&Settings, &Method)>,
) -> Result<String, Error> {
    let mut text = String::new();
    if let Some(header) = header {
        let _ = writeln!(text, "! {header}");
    }
    write_link0(&mut text, settings, stem);
    let basis_sections = write_route(&mut text, settings, frame, method, false)?;

    if let Some((reactant, product)) = endpoints {
        section(&mut text, settings, &format!("{title} reactant"), reactant);
        section(&mut text, settings, &format!("{title} product"), product);
        if settings.job == Job::Qst3 {
            section(&mut text, settings, &format!("{title} TS guess"), frame);
        }
    } else {
        section(&mut text, settings, title, frame);
    }
    text.push_str(&basis_sections);
    if let Some((high, high_method)) = refinement {
        let _ = writeln!(text, "--Link1--\n%oldchk={stem}.chk");
        write_link0(&mut text, high, &format!("{stem}_refine"));
        let basis_sections = write_route(&mut text, high, frame, high_method, true)?;
        text.push_str(&basis_sections);
    }
    Ok(text)
}

fn write_link0(text: &mut String, settings: &Settings, stem: &str) {
    let cores = settings.cores;
    let memory = settings.memory_gb;
    let _ = writeln!(
        text,
        "%nprocshared={cores}\n%mem={memory}GB\n%chk={stem}.chk"
    );
}

fn write_route(
    text: &mut String,
    settings: &Settings,
    frame: &Frame,
    method: &Method,
    following_step: bool,
) -> Result<String, Error> {
    text.push_str("#p ");
    let base = method.base;
    if settings.multiplicity > 1 {
        let upper = base.to_ascii_uppercase();
        if !upper.starts_with('U') && !upper.starts_with("RO") {
            text.push('U');
        }
    }
    text.push_str(base);
    let basis = single_line(settings.basis.trim());
    let basis = basis_name(&basis);
    let mixed_basis = if method.builtin_basis {
        None
    } else {
        mixed_basis(&basis, &settings.metal_basis, frame)?
    };
    if let Some((route, _)) = &mixed_basis {
        let _ = write!(text, "/{route}");
    } else if !method.builtin_basis && !basis.is_empty() {
        let _ = write!(text, "/{basis}");
    }
    text.push_str(match method.dispersion {
        Some(Dispersion::D3Bj) => " EmpiricalDispersion=GD3BJ",
        Some(Dispersion::D3) => " EmpiricalDispersion=GD3",
        None => "",
    });
    let mut extra = single_line(settings.extra.trim());
    let has_opt = gaussian_route_has_keyword(&extra, "Opt");
    let has_freq = gaussian_route_has_keyword(&extra, "Freq");
    match settings.job {
        Job::SinglePoint => text.push_str(" SP"),
        Job::ExcitedStates => {
            let options = &settings.excited_states;
            let keyword = if options.tda { "TDA" } else { "TD" };
            let spin = if options.triplets { "50-50," } else { "" };
            let _ = write!(text, " {keyword}=({spin}NStates={})", options.n_states);
        }
        Job::Optimize | Job::OptFreq | Job::TwoLevel if !has_opt => text.push_str(" Opt=Tight"),
        Job::TransitionState => extra = write_transition_opt(text, &extra, &["TS", "CalcFC"])?,
        Job::Qst2 => extra = write_transition_opt(text, &extra, &["QST2"])?,
        Job::Qst3 => extra = write_transition_opt(text, &extra, &["QST3"])?,
        Job::Irc => {
            let _ = write!(text, " IRC=(CalcFC,MaxPoints={})", settings.irc_points);
        }
        Job::Stability => text.push_str(" Stable=Opt"),
        Job::Nmr => text.push_str(" NMR=GIAO"),
        Job::RingCurrent => {
            // Gaussian 09 D.01 release notes, p. 3. Keep the input coordinate frame.
            text.push_str(" NMR=CSGT IOp(10/93=1)");
            if !gaussian_route_has_keyword(&extra, "NoSymm") {
                text.push_str(" NoSymm");
            }
        }
        Job::Hirshfeld => text.push_str(" Pop=Hirshfeld"),
        Job::Nbo => text.push_str(" Pop=NBO"),
        Job::Nbo7 => text.push_str(" Pop=NBO7"),
        _ => {}
    }
    if matches!(
        settings.job,
        Job::OptFreq
            | Job::TwoLevel
            | Job::Frequencies
            | Job::TransitionState
            | Job::Qst2
            | Job::Qst3
    ) && !has_freq
    {
        text.push_str(" Freq");
    }
    if !method.builtin_basis && !gaussian_route_has_keyword(&extra, "SCF") {
        text.push_str(" SCF=Tight");
    }
    if let Some(solvent) = settings.solvation.solvent() {
        let model = settings.solvation;
        let _ = write!(text, " SCRF=({model},Solvent={})", solvent.gaussian());
    }
    if following_step {
        text.push_str(" Geom=AllCheck");
    }
    if !extra.is_empty() {
        let _ = write!(text, " {extra}");
    }
    text.push_str("\n\n");

    Ok(mixed_basis.map_or_else(String::new, |(_, sections)| sections))
}

fn opt_convergence(option: &str) -> bool {
    ["Loose", "Tight", "VeryTight", "VTight"]
        .iter()
        .any(|threshold| option.eq_ignore_ascii_case(threshold))
}

/// Add user options to the single Opt keyword that selects the saddle search.
fn write_transition_opt(
    text: &mut String,
    extra: &str,
    required: &[&str],
) -> Result<String, Error> {
    let mut options = required.to_vec();
    let mut remaining = Vec::new();
    let mut consumed = 0;
    let trim_separators = |c: char| c.is_ascii_whitespace() || matches!(c, ',' | '/');
    for (start, item) in gaussian_route_items(extra) {
        let key = item.split(['(', '=', '!']).next().unwrap_or_default();
        if start < consumed || !key.eq_ignore_ascii_case("Opt") {
            continue;
        }
        remaining.push(extra[consumed..start].trim_matches(trim_separators));
        consumed = start + key.len();
        let tail = extra[consumed..].trim_start();
        let value = if let Some(rest) = tail.strip_prefix('=') {
            rest.trim_start()
        } else if tail.starts_with('(') {
            tail
        } else {
            continue;
        };
        let (_, item) = gaussian_route_items(value).next().unwrap_or_default();
        let argument = item.split_once('!').map_or(item, |(code, _)| code);
        consumed = extra.len() - value.len() + argument.len();
        let argument = argument
            .strip_prefix('(')
            .and_then(|inner| inner.strip_suffix(')'))
            .unwrap_or(argument);
        for option in argument.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if options
                .iter()
                .any(|known| known.eq_ignore_ascii_case(option))
            {
                continue;
            }
            let name = option
                .split('=')
                .next()
                .unwrap_or_default()
                .trim()
                .to_ascii_uppercase();
            let changes_goal = matches!(name.as_str(), "TS" | "QST2" | "QST3" | "MIN" | "SADDLE");
            let replaces_calcfc = required.contains(&"CalcFC")
                && matches!(name.as_str(), "READFC" | "RCFC" | "FCCARDS" | "CALCALL");
            if changes_goal || replaces_calcfc {
                return Err(Error::Invalid(format!(
                    "Opt={option} conflicts with the selected transition-state task."
                )));
            }
            if opt_convergence(option) {
                options.retain(|known| !opt_convergence(known));
            }
            options.push(option);
        }
    }
    remaining.push(extra[consumed..].trim_matches(trim_separators));
    if !options.iter().any(|option| opt_convergence(option)) {
        options.insert(required.len(), "Tight");
    }
    let _ = write!(text, " Opt=({})", options.join(","));
    Ok(remaining
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" "))
}

// Gaussian 16 Gen/GenECP and Pseudo: https://gaussian.com/gen/ and
// https://gaussian.com/pseudo/. GenECP already implies Pseudo=Read.
// The basis and ECP are separate blank-line-terminated sections.
fn mixed_basis(
    main: &str,
    selection: &str,
    frame: &Frame,
) -> Result<Option<(&'static str, String)>, Error> {
    let metals = metal_elements(frame.numbers.iter().copied());
    let Some(selection) = MetalBasis::parse(selection, &metals)? else {
        return Ok(None);
    };
    let basis = selection.basis;
    let covers: fn(u8) -> bool = match basis.to_ascii_uppercase().as_str() {
        "LANL2TZ(F)" => {
            return Err(Error::Invalid(
                "Gaussian: use LANL2DZ or Basis / ECP.".into(),
            ));
        }
        "LANL2DZ" | "LANL2MB" => lanl2dz_covers,
        "SDD" | "SDDALL" => |z| matches!(z, 21..=86 | 89..=103),
        "CEP-4G" | "CEP-31G" | "CEP-121G" => |z| z <= 86,
        "QZVP" | "QZVPP" => def2_covers,
        _ if is_def2_basis(basis) => def2_covers,
        _ => |_| true,
    };
    let common_covers = common_basis_coverage(Program::Gaussian, basis);
    check_coverage(&metals, basis, |z| covers(z) && common_covers(z))?;
    let metal_ecp = selection.resolve_ecp(basis_ecp(basis), Program::Gaussian, &metals)?;
    let main_elements = unique_elements(
        frame
            .numbers
            .iter()
            .copied()
            .filter(|&z| !is_metal_basis_element(z)),
    );
    let mut text = String::new();
    if !main_elements.is_empty() {
        let elements = symbols(&main_elements, " ");
        let _ = writeln!(text, "{elements} 0\n{main}\n****");
    }
    let elements = symbols(&metals, " ");
    let basis = basis_name(basis);
    let _ = writeln!(text, "{elements} 0\n{basis}\n****\n");

    let mut has_ecp = false;
    for (elements, potential) in [(&main_elements, basis_ecp(main)), (&metals, metal_ecp)] {
        let Some(ecp) = potential else {
            continue;
        };
        let elements: Vec<_> = elements
            .iter()
            .copied()
            .filter(|&z| ecp.applies(z))
            .collect();
        if !elements.is_empty() {
            let elements = symbols(&elements, " ");
            let ecp = ecp.name_for(Program::Gaussian);
            let _ = writeln!(text, "{elements} 0\n{ecp}");
            has_ecp = true;
        }
    }
    let route = if has_ecp {
        text.push('\n');
        "GenECP"
    } else {
        "Gen"
    };
    Ok(Some((route, text)))
}

fn basis_ecp(basis: &str) -> Option<Ecp<'_>> {
    // Gaussian Gen/GenECP manual (https://www.conflex.co.jp/gaussian_support/gen.php):
    // the ECP name `def2` (or its synonym `QZV`) in GenECP input requests the
    // potential used by both the def2 and QZV basis sets.
    match basis.to_ascii_uppercase().as_str() {
        "LANL2DZ" => Some(Ecp::new("LANL2DZ", lanl2dz_covers)),
        "LANL2MB" => Some(Ecp::new("LANL2MB", lanl2dz_covers)),
        "SDD" => Some(Ecp::new("SDD", |z| matches!(z, 19..=86 | 89..=103))),
        "SDDALL" => Some(Ecp::new("SDDALL", |z| matches!(z, 3..=86 | 89..=103))),
        "CEP-4G" | "CEP-31G" | "CEP-121G" => Some(Ecp::new(basis, |z| matches!(z, 3..=86))),
        "QZVP" | "QZVPP" => Some(Ecp::new("def2", past_krypton)),
        _ if is_def2_basis(basis) => Some(Ecp::new("def2", past_krypton)),
        _ => None,
    }
}

fn def2_covers(number: u8) -> bool {
    matches!(number, 1..=57 | 72..=86)
}

fn check_coverage(metals: &[u8], basis: &str, covers: impl Fn(u8) -> bool) -> Result<(), Error> {
    let unsupported: Vec<_> = metals.iter().copied().filter(|&z| !covers(z)).collect();
    if unsupported.is_empty() {
        Ok(())
    } else {
        let elements = symbols(&unsupported, ", ");
        Err(Error::Invalid(format!(
            "Gaussian: no {basis} for {elements}."
        )))
    }
}

fn basis_name(basis: &str) -> Cow<'_, str> {
    let upper = basis.to_ascii_uppercase();
    match upper.strip_prefix("DEF2-") {
        Some("SV(P)") => "Def2SVPP".into(),
        Some(suffix) => format!("Def2{suffix}").into(),
        None => basis.into(),
    }
}

fn section(text: &mut String, settings: &Settings, title: &str, frame: &Frame) {
    let _ = writeln!(
        text,
        "{title}\n\n{} {}",
        settings.charge, settings.multiplicity
    );
    write_atoms(text, frame, Program::Gaussian);
    text.push('\n');
}
