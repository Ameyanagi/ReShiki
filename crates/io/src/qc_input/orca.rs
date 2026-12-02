//! ORCA 6 input: the keyword line, %pal, %maxcore, job blocks and the xyz block.
use std::fmt::Write;

use super::{
    Dispersion, Error, File, Frame, Geometry, Job, Method, Program, Settings, Solvation,
    single_line, write_atoms, write_orca_hess, xyz,
};

pub(super) fn maxcore(settings: &Settings) -> u64 {
    u64::from(settings.memory_gb) * 768 / u64::from(settings.cores)
}

pub(super) fn has_orbital_basis(extra: &str) -> bool {
    let code = extra.split('#').next().unwrap_or_default();
    code.split('"')
        .step_by(2)
        .flat_map(str::split_ascii_whitespace)
        .take_while(|keyword| !keyword.starts_with('%'))
        .any(is_orbital_basis)
}

fn is_orbital_basis(keyword: &str) -> bool {
    let upper = keyword.to_ascii_uppercase();
    let keyword = upper.as_str();
    if matches!(keyword, "STO-3G" | "3-21G") {
        return true;
    }
    if let Some(name) = keyword.strip_prefix("DEF2-") {
        return matches!(
            name,
            "SV(P)"
                | "SVP"
                | "TZVP"
                | "TZVP(-F)"
                | "TZVPP"
                | "QZVP"
                | "QZVPP"
                | "SVPD"
                | "TZVPD"
                | "TZVPPD"
                | "QZVPD"
                | "QZVPPD"
        );
    }
    if let Some(name) = keyword.strip_prefix("MA-DEF2-") {
        return matches!(
            name,
            "SV(P)" | "SVP" | "MSVP" | "TZVP" | "TZVP(-F)" | "TZVPP" | "QZVPP"
        );
    }
    let unaugmented = keyword.strip_prefix("AUG-").unwrap_or(keyword);
    if let Some(order) = unaugmented.strip_prefix("PCSEG-") {
        return matches!(order, "0" | "1" | "2" | "3" | "4");
    }
    if let Some(size) = ["CC-PV", "CC-PCV", "CC-PWCV"]
        .into_iter()
        .find_map(|prefix| unaugmented.strip_prefix(prefix))
    {
        let size = size.strip_suffix("-F12").unwrap_or(size);
        let size = size.strip_suffix("-PP").unwrap_or(size);
        return matches!(size, "DZ" | "TZ" | "QZ" | "5Z" | "6Z");
    }
    let Some(pople) = keyword
        .strip_prefix("6-311")
        .or_else(|| keyword.strip_prefix("6-31"))
    else {
        return false;
    };
    let pople = pople
        .strip_prefix("++")
        .or_else(|| pople.strip_prefix('+'))
        .unwrap_or(pople);
    matches!(
        pople,
        "G" | "G*"
            | "G**"
            | "G(D)"
            | "G(D,P)"
            | "G(2D)"
            | "G(2D,P)"
            | "G(2D,2P)"
            | "G(2DF)"
            | "G(2DF,2P)"
            | "G(2DF,2PD)"
            | "G(3DF)"
            | "G(3DF,2P)"
            | "G(3DF,3PD)"
    )
}

fn is_coupled_cluster(base: &str) -> bool {
    ["CCSD", "QCISD", "DLPNO-CCSD"]
        .iter()
        .any(|prefix| base.starts_with(prefix))
}

fn has_auxiliary_basis(keywords: &str) -> bool {
    keywords
        .split('#')
        .next()
        .unwrap_or_default()
        .split_ascii_whitespace()
        .any(|word| {
            word.eq_ignore_ascii_case("AutoAux")
                || word
                    .rsplit_once('/')
                    .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case("C"))
        })
}

pub(super) fn warn_about_method(
    settings: &Settings,
    method: &Method,
    method_name: &str,
    warnings: &mut Vec<String>,
) {
    if method.requires_single_point() {
        return;
    }
    let base = method.base.to_ascii_uppercase();
    if is_coupled_cluster(&base)
        && matches!(
            settings.job,
            Job::Optimize | Job::OptFreq | Job::TransitionState | Job::Irc | Job::NebTs
        )
    {
        warnings.push(format!(
            "ORCA has no analytic gradients for {method_name}; add NumGrad under Extra keywords."
        ));
    }
    if (base.contains("RI-") || base.contains("RIMP2") || base.starts_with("DLPNO"))
        && !has_auxiliary_basis(&settings.extra)
        && !has_auxiliary_basis(&settings.basis)
    {
        warnings.push(format!(
            "{method_name} needs an auxiliary basis: add e.g. def2-SVP/C or AutoAux under Extra keywords."
        ));
    }
}

pub(super) fn write(
    settings: &Settings,
    geometry: &Geometry,
    endpoints: Option<(&Frame, &Frame)>,
    method: &Method,
    title: &str,
    stem: &str,
    header: Option<&str>,
) -> Result<(String, Vec<File>), Error> {
    let mut text = String::new();
    if let Some(header) = header {
        let _ = writeln!(text, "# {header}");
    }
    let _ = writeln!(text, "# {title}");
    text.push_str("! ");
    let base = method.base;
    let upper = base.to_ascii_uppercase();
    let mp2 = upper.contains("MP2");
    let coupled_cluster = is_coupled_cluster(&upper);
    // ORCA 6 has no analytic Hessians for MP2, double hybrids or DLPNO methods.
    let numerical_frequencies =
        mp2 || upper.contains("PLYP") || upper.starts_with("DLPNO") || coupled_cluster;
    if settings.multiplicity > 1 {
        let wave_function = upper == "HF" || mp2 || coupled_cluster || upper.starts_with("DLPNO");
        text.push_str(if wave_function { "UHF " } else { "UKS " });
    }
    text.push_str(base);
    text.push_str(match method.dispersion {
        Some(Dispersion::D3Bj) => " D3BJ",
        Some(Dispersion::D3) => " D3ZERO",
        None => "",
    });
    let basis = single_line(settings.basis.trim());
    if !method.builtin_basis && !basis.is_empty() {
        let _ = write!(text, " {basis}");
    }
    let extra = single_line(settings.extra.trim());
    if method.requires_single_point()
        && !has_auxiliary_basis(&basis)
        && !has_auxiliary_basis(&extra)
    {
        text.push_str(" AutoAux");
    }
    text.push_str(match settings.job {
        Job::SinglePoint => " SP",
        Job::Optimize | Job::OptFreq => " Opt",
        Job::TransitionState => " OptTS",
        Job::Irc => " IRC",
        Job::NebTs => " NEB-TS",
        Job::Qst2 | Job::Qst3 => "", // Rejected by write before dispatch.
    });
    if matches!(
        settings.job,
        Job::OptFreq | Job::TransitionState | Job::NebTs
    ) {
        text.push_str(if numerical_frequencies {
            " NumFreq"
        } else {
            " Freq"
        });
    }
    if let Solvation::Cpcm(solvent) = settings.solvation {
        let _ = write!(text, " CPCM({solvent})");
    }
    if !extra.is_empty() {
        let _ = write!(text, " {extra}");
    }
    text.push('\n');

    let cores = settings.cores;
    if cores > 1 {
        let _ = writeln!(text, "%pal nprocs {cores} end");
    }
    let _ = writeln!(text, "%maxcore {}", maxcore(settings));
    if let Solvation::Smd(solvent) = settings.solvation {
        let _ = writeln!(text, "%cpcm\n  smd true\n  SMDsolvent \"{solvent}\"\nend");
    }

    let has_companions = endpoints.is_some()
        || (matches!(settings.job, Job::TransitionState | Job::Irc)
            && geometry.hessian().is_some());
    let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    if has_companions && !stem.chars().any(safe) {
        return Err(Error::Invalid(
            "Choose an input file name with an ASCII letter, digit, period, underscore or hyphen for ORCA companion files."
                .into(),
        ));
    }
    let companion_stem: String = stem
        .chars()
        .map(|c| if safe(c) { c } else { '_' })
        .collect();
    let mut files = Vec::new();
    let frame = geometry.frame;
    if matches!(settings.job, Job::TransitionState | Job::Irc) {
        let hess_name = if let Some(hessian) = geometry.hessian() {
            // ORCA writes its own `{stem}.hess` after Freq; keep the xTB one apart.
            let name = format!("{companion_stem}_xtb.hess");
            files.push(File {
                name: name.clone(),
                text: write_orca_hess(frame, hessian)?,
            });
            Some(name)
        } else {
            None
        };
        if settings.job == Job::TransitionState {
            text.push_str("%geom\n");
            if let Some(name) = hess_name {
                let _ = writeln!(text, "  InHess Read\n  InHessName \"{name}\"");
            } else {
                text.push_str("  Calc_Hess true\n");
            }
        } else {
            let _ = writeln!(text, "%irc\n  MaxIter {}", settings.irc_points);
            if let Some(name) = hess_name {
                let _ = writeln!(text, "  InitHess read\n  Hess_Filename \"{name}\"");
            }
        }
        text.push_str("end\n");
    }

    let inline = if let Some((reactant, product)) = endpoints {
        let product_name = format!("{companion_stem}_product.xyz");
        let ts_name = format!("{companion_stem}_ts.xyz");
        let _ = writeln!(
            text,
            "%neb\n  NEB_End_XYZFile \"{product_name}\"\n  NEB_TS_XYZFile \"{ts_name}\"\n  NImages {}\nend",
            settings.neb_images
        );
        files.push(File {
            name: product_name,
            text: xyz::frame(product, &format!("{title} product")),
        });
        files.push(File {
            name: ts_name,
            text: xyz::frame(frame, &format!("{title} TS guess")),
        });
        reactant
    } else {
        frame
    };
    let _ = writeln!(
        text,
        "\n* xyz {} {}",
        settings.charge, settings.multiplicity
    );
    write_atoms(&mut text, inline, Program::Orca);
    text.push_str("*\n");
    Ok((text, files))
}
