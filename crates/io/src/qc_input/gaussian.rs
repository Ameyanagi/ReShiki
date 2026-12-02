//! Gaussian 16 input: Link 0 lines, the route, and one molecule section per structure.
use std::{borrow::Cow, fmt::Write};

use super::metal_basis::{
    Ecp, MetalBasis, common_basis_coverage, is_def2_basis, is_metal_basis_element, lanl2dz_covers,
    past_krypton, symbols, unique_elements,
};
use super::{
    Dispersion, Error, Frame, Job, Method, Program, Settings, metal_elements, single_line,
    write_atoms,
};

pub(super) fn write(
    settings: &Settings,
    frame: &Frame,
    endpoints: Option<(&Frame, &Frame)>,
    method: &Method,
    title: &str,
    stem: &str,
    header: Option<&str>,
) -> Result<String, Error> {
    let mut text = String::new();
    if let Some(header) = header {
        let _ = writeln!(text, "! {header}");
    }
    let cores = settings.cores;
    let memory = settings.memory_gb;
    let _ = writeln!(
        text,
        "%nprocshared={cores}\n%mem={memory}GB\n%chk={stem}.chk"
    );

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
    match settings.job {
        Job::SinglePoint => text.push_str(" SP"),
        Job::ExcitedStates => {
            let options = &settings.excited_states;
            let keyword = if options.tda { "TDA" } else { "TD" };
            let spin = if options.triplets { "Triplets," } else { "" };
            let _ = write!(text, " {keyword}=({spin}NStates={})", options.n_states);
        }
        Job::Optimize => text.push_str(" Opt"),
        Job::OptFreq => text.push_str(" Opt Freq"),
        Job::TransitionState => text.push_str(" Opt=(TS,CalcFC,NoEigenTest) Freq"),
        Job::Qst2 => text.push_str(" Opt=QST2 Freq"),
        Job::Qst3 => text.push_str(" Opt=QST3 Freq"),
        Job::Irc => {
            let _ = write!(text, " IRC=(CalcFC,MaxPoints={})", settings.irc_points);
        }
        Job::NebTs => {} // Rejected by write before dispatch.
    }
    if let Some(solvent) = settings.solvation.solvent() {
        let model = settings.solvation;
        let _ = write!(text, " SCRF=({model},Solvent={})", solvent.gaussian());
    }
    let extra = single_line(settings.extra.trim());
    if !extra.is_empty() {
        let _ = write!(text, " {extra}");
    }
    text.push_str("\n\n");

    if let Some((reactant, product)) = endpoints {
        section(&mut text, settings, &format!("{title} reactant"), reactant);
        section(&mut text, settings, &format!("{title} product"), product);
        if settings.job == Job::Qst3 {
            section(&mut text, settings, &format!("{title} TS guess"), frame);
        }
    } else {
        section(&mut text, settings, title, frame);
    }
    if let Some((_, sections)) = mixed_basis {
        text.push_str(&sections);
    }
    Ok(text)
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
    let main = if main.is_empty() { "STO-3G" } else { main };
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
