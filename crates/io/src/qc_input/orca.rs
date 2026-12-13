//! ORCA 6 input: the keyword line, %pal, %maxcore, job blocks and the xyz block.
use std::fmt::Write;

use super::hess;
use super::metal_basis::{
    Ecp, MetalBasis, common_basis_coverage, element_symbol, is_all_electron_basis, is_def2_basis,
    is_recontracted_def2, lanl2dz_covers, past_krypton, symbols,
};
use super::{
    Dispersion, Error, File, Frame, Geometry, Job, Method, Program, Settings, Solvation,
    metal_elements, orca_memory_per_core, single_line, write_atoms, write_orca_hess, xyz,
};

pub(super) fn has_orbital_basis(extra: &str) -> bool {
    orbital_basis("", extra).is_some()
        || extra_directives(extra).any(|start| {
            extra[start..]
                .split_ascii_whitespace()
                .next()
                .is_some_and(|word| word.eq_ignore_ascii_case("%basis"))
        })
}

pub(super) fn input_keywords(input: &str) -> impl Iterator<Item = &str> {
    simple_keywords(input).filter(|keyword| !keyword.contains('"'))
}

pub(super) fn orbital_basis<'a>(basis: &'a str, extra: &'a str) -> Option<&'a str> {
    let not_auxiliary = |&keyword: &&str| {
        !keyword.rsplit_once('/').is_some_and(|(_, suffix)| {
            ["C", "J", "JK"]
                .iter()
                .any(|auxiliary| suffix.eq_ignore_ascii_case(auxiliary))
        })
    };
    input_keywords(basis)
        .chain(input_keywords(extra))
        .filter(not_auxiliary)
        .find(|keyword| {
            is_orbital_basis(keyword)
                || is_all_electron_basis(Program::Orca, keyword)
                || (!is_def2_basis(keyword) && basis_ecp(keyword).is_some())
        })
        // Keep a manually supplied basis even when it is outside the known catalog.
        .or_else(|| input_keywords(basis).find(not_auxiliary))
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
    input_keywords(keywords).any(|word| {
        word.eq_ignore_ascii_case("AutoAux")
            || word
                .rsplit_once('/')
                .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case("C"))
    })
}

fn matching_auxiliary(basis: &str) -> Option<&str> {
    let basis = basis.trim();
    match basis.to_ascii_uppercase().as_str() {
        "DEF2-SVP" | "DEF2-TZVP" | "DEF2-TZVPP" | "DEF2-QZVP" | "DEF2-QZVPP" | "CC-PVDZ"
        | "CC-PVTZ" | "CC-PVQZ" | "AUG-CC-PVDZ" | "AUG-CC-PVTZ" | "AUG-CC-PVQZ" => Some(basis),
        _ => None,
    }
}

pub(super) fn extra_tokens(input: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut remaining = input;
    std::iter::from_fn(move || {
        loop {
            remaining = remaining.trim_start_matches(|c: char| c.is_ascii_whitespace());
            if !remaining.starts_with('#') {
                break;
            }
            remaining = remaining
                .find(['\r', '\n'])
                .map_or("", |end| &remaining[end..]);
        }
        if remaining.is_empty() {
            return None;
        }
        let start = input.len() - remaining.len();
        let mut quoted = false;
        let end = remaining
            .char_indices()
            .find_map(|(index, c)| {
                if c == '"' {
                    quoted = !quoted;
                }
                (!quoted && (c.is_ascii_whitespace() || c == '#')).then_some(index)
            })
            .unwrap_or(remaining.len());
        let (word, rest) = remaining.split_at(end);
        remaining = rest;
        Some((start, word))
    })
}

fn extra_directives(input: &str) -> impl Iterator<Item = usize> {
    extra_tokens(input).filter_map(|(start, word)| word.starts_with('%').then_some(start))
}

fn directive_name<'a>(
    tokens: &mut impl Iterator<Item = (usize, &'a str)>,
) -> Option<(usize, &'a str)> {
    let (start, token) = tokens.next()?;
    match token.strip_prefix('%')? {
        "" => tokens.next(),
        name => Some((start + 1, name)),
    }
}

// ORCA 6.1 manual, Table 2.2. A value can also be on the following line.
fn global_line_end(directive: &str, section: &str, name_end: usize) -> Option<usize> {
    const GLOBALS: [&str; 7] = [
        "base",
        "cclib",
        "id",
        "ljcoefficients",
        "maxcore",
        "moinp",
        "pointcharges",
    ];
    if !GLOBALS
        .iter()
        .any(|global| directive.eq_ignore_ascii_case(global))
    {
        return None;
    }
    let value_end = extra_tokens(&section[name_end..])
        .find(|(_, word)| *word != "=")
        .map_or(section.len(), |(start, value)| {
            name_end + start + value.len()
        });
    Some(
        section[value_end..]
            .find(['\r', '\n'])
            .map_or(section.len(), |offset| value_end + offset),
    )
}

fn compact_pal(line: &str) -> Option<&str> {
    if line.contains(['\r', '\n']) {
        return None;
    }
    let mut tokens = extra_tokens(line);
    if !directive_name(&mut tokens)?.1.eq_ignore_ascii_case("pal")
        || !tokens.next()?.1.eq_ignore_ascii_case("nprocs")
    {
        return None;
    }
    let (start, count) = tokens.next()?;
    if count.parse::<u32>().is_err() || tokens.next().is_some() {
        return None;
    }
    line.get(..start + count.len())
}

// The last unquoted `end` before the next directive closes the block. Earlier
// `end` tokens may close nested options such as %basis NewGTO or %geom Constraints.
fn extra_sections(input: &str) -> impl Iterator<Item = (Option<&str>, &str)> {
    let mut directives = extra_directives(input).peekable();
    let prefix_end = directives.peek().copied().unwrap_or(input.len());
    std::iter::once((None, &input[..prefix_end])).chain(std::iter::from_fn(move || {
        let start = directives.next()?;
        let (name_start, directive) = directive_name(&mut extra_tokens(&input[start..]))?;
        if directive.eq_ignore_ascii_case("compound") {
            directives.by_ref().for_each(drop);
            return Some((Some(input[start..].trim_end()), ""));
        }
        let end = directives.peek().copied().unwrap_or(input.len());
        let section = &input[start..end];
        let block_end = global_line_end(directive, section, name_start + directive.len())
            .unwrap_or_else(|| {
                extra_tokens(section)
                    .filter_map(|(index, word)| {
                        word.eq_ignore_ascii_case("end")
                            .then_some(index + word.len())
                    })
                    .last()
                    .unwrap_or_else(|| {
                        let line_end = section.find(['\r', '\n']).unwrap_or(section.len());
                        if compact_pal(&section[..line_end]).is_some() {
                            line_end
                        } else {
                            section.len()
                        }
                    })
            });
        Some((Some(section[..block_end].trim_end()), &section[block_end..]))
    }))
}

fn simple_keywords(input: &str) -> impl Iterator<Item = &str> {
    extra_sections(input).flat_map(|(_, simple)| extra_tokens(simple).map(|(_, word)| word))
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

fn numerical_frequencies(settings: &Settings, method: &Method) -> bool {
    let base = method.base.to_ascii_uppercase();
    // ORCA 6 dropped analytical MP2 Hessians. SMD has analytical gradients.
    matches!(settings.solvation, Solvation::Smd(_))
        || base.contains("MP2")
        || base.contains("PLYP")
        || base.contains("DSD-")
        || is_coupled_cluster(&base)
        || (method.builtin_basis && !method.composite)
}

fn write_keywords(text: &mut String, settings: &Settings, method: &Method) {
    text.push_str("! ");
    let base = method.base;
    let upper = base.to_ascii_uppercase();
    let mp2 = upper.contains("MP2");
    let coupled_cluster = is_coupled_cluster(&upper);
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
    let extra = simple_keywords(&settings.extra)
        .collect::<Vec<_>>()
        .join(" ");
    let has_keyword = |choices: &[&str]| {
        input_keywords(&basis)
            .chain(input_keywords(&extra))
            .any(|word| {
                choices
                    .iter()
                    .any(|choice| word.eq_ignore_ascii_case(choice))
            })
    };
    if method.requires_single_point() {
        if !has_auxiliary_basis(&basis) && !has_auxiliary_basis(&extra) {
            if let Some(aux) = orbital_basis(&basis, &extra)
                .and_then(matching_auxiliary)
                .filter(|_| !super::metal_basis::has_selection(&settings.metal_basis))
            {
                let _ = write!(text, " {aux}/C");
            } else {
                text.push_str(" AutoAux");
            }
        }
        if !has_keyword(&["LoosePNO", "NormalPNO", "TightPNO"]) {
            text.push_str(" TightPNO");
        }
    }
    text.push_str(match settings.job {
        Job::SinglePoint => " SP",
        Job::ExcitedStates | Job::Nmr | Job::Frequencies => "",
        Job::RingCurrent => " NMR KeepDens",
        Job::Optimize | Job::OptFreq | Job::TwoLevel => {
            if has_keyword(&["Opt", "LooseOpt", "NormalOpt", "TightOpt", "VeryTightOpt"]) {
                ""
            } else {
                " TightOpt"
            }
        }
        Job::TransitionState
            if has_keyword(&["LooseOpt", "NormalOpt", "TightOpt", "VeryTightOpt"]) =>
        {
            " OptTS"
        }
        Job::TransitionState => " OptTS TightOpt",
        Job::Irc => " IRC",
        Job::NebTs => " NEB-TS",
        Job::Stability => " STABILITY",
        Job::Hirshfeld => " Hirshfeld",
        Job::Nbo => " NBO",
        Job::Qst2 | Job::Qst3 | Job::Nbo7 => "", // Rejected by write before dispatch.
    });
    if matches!(
        settings.job,
        Job::OptFreq | Job::TransitionState | Job::NebTs | Job::Frequencies | Job::TwoLevel
    ) && !has_keyword(&["Freq", "AnFreq", "NumFreq"])
    {
        text.push_str(if numerical_frequencies(settings, method) {
            " NumFreq"
        } else {
            " Freq"
        });
    }
    if (!method.builtin_basis || method.composite)
        && !has_keyword(&[
            "SloppySCF",
            "LooseSCF",
            "NormalSCF",
            "StrongSCF",
            "TightSCF",
            "VeryTightSCF",
            "ExtremeSCF",
        ])
    {
        text.push_str(" TightSCF");
    }
    if let Solvation::Cpcm(solvent) = settings.solvation {
        let _ = write!(text, " CPCM({solvent})");
    }
    if !extra.is_empty() {
        let _ = write!(text, " {extra}");
    }
    text.push('\n');
}

fn write_resources(text: &mut String, settings: &Settings) {
    let cores = settings.cores;
    if cores > 1 {
        let _ = writeln!(text, "%pal nprocs {cores} end");
    }
    let _ = writeln!(
        text,
        "%maxcore {}",
        orca_memory_per_core(settings.cores, settings.memory_gb)
    );
}

fn write_extra_blocks(text: &mut String, extra: &str) {
    for block in extra_sections(extra).filter_map(|(block, _)| block) {
        if let Some(pal) = compact_pal(block) {
            // Unlike global settings, a PAL block requires `end`.
            let _ = writeln!(text, "{pal} end");
        } else {
            let _ = writeln!(text, "{block}");
        }
    }
}

fn write_model_blocks(
    text: &mut String,
    settings: &Settings,
    method: &Method,
    frame: &Frame,
) -> Result<(), Error> {
    if let Solvation::Smd(solvent) = settings.solvation {
        let _ = writeln!(text, "%cpcm\n  smd true\n  SMDsolvent \"{solvent}\"\nend");
    }
    if !method.builtin_basis {
        write_metal_basis(text, settings, frame)?;
    }
    Ok(())
}

fn write_geometry(text: &mut String, settings: &Settings, frame: &Frame) {
    let _ = writeln!(
        text,
        "\n* xyz {} {}",
        settings.charge, settings.multiplicity
    );
    write_atoms(text, frame, Program::Orca);
    text.push_str("*\n");
}

pub(super) fn write(
    settings: &Settings,
    geometry: &Geometry,
    endpoints: Option<(&Frame, &Frame)>,
    method: &Method,
    (title, header): (&str, Option<&str>),
    stem: &str,
    refinement: Option<(&Settings, &Method)>,
) -> Result<(String, Vec<File>), Error> {
    let mut text = String::new();
    if let Some(header) = header {
        let _ = writeln!(text, "# {header}");
    }
    let _ = writeln!(text, "# {title}");
    if let Some(high) = refinement {
        write_resources(&mut text, settings);
        write_geometry(&mut text, settings, geometry.frame);
        text.push_str("\n%compound\n");
        for (stage, method) in [(settings, method), high] {
            let mut step = String::new();
            write_keywords(&mut step, stage, method);
            write_model_blocks(&mut step, stage, method, geometry.frame)?;
            write_extra_blocks(&mut step, &stage.extra);
            text.push_str("  NewStep\n");
            for line in step.lines() {
                let _ = writeln!(text, "    {line}");
            }
            text.push_str("  StepEnd\n");
        }
        text.push_str("end\n");
        return Ok((text, Vec::new()));
    }
    write_keywords(&mut text, settings, method);
    write_resources(&mut text, settings);
    write_model_blocks(&mut text, settings, method, geometry.frame)?;

    if settings.job == Job::ExcitedStates {
        // Print the complete spectrum so the importer can verify Molden companions.
        text.push_str("%output\n  Print[P_OrbEn] 2\nend\n");
        let options = &settings.excited_states;
        let _ = writeln!(
            text,
            "%tddft\n  NRoots {}\n  TDA {}",
            options.n_states, options.tda
        );
        if options.triplets {
            text.push_str("  Triplets true\n");
        }
        if !options.nto_states.is_empty() {
            let roots = options
                .nto_states
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let _ = writeln!(text, "  DoNTO true\n  NTOStates {roots}");
        }
        text.push_str("end\n");
    }

    let initial_hessian = match settings.job {
        Job::TransitionState => geometry.hessian(),
        Job::Irc => geometry.supplied_orca_irc_hessian(),
        _ => None,
    };
    let has_companions = endpoints.is_some() || initial_hessian.is_some();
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
        let hess_name = if let Some(hessian) = initial_hessian {
            // ORCA writes its own `{stem}.hess` after Freq; keep the xTB one apart.
            let suffix = if settings.job == Job::Irc {
                "irc"
            } else {
                "xtb"
            };
            let name = format!("{companion_stem}_{suffix}.hess");
            files.push(File {
                name: name.clone(),
                text: if settings.job == Job::Irc {
                    hess::write_for_irc(frame, hessian)?
                } else {
                    write_orca_hess(frame, hessian)?
                },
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
            } else if numerical_frequencies(settings, method) {
                text.push_str("  InitHess calc_numfreq\n");
            } else {
                text.push_str("  InitHess calc_anfreq\n");
            }
        }
        text.push_str("end\n");
    }

    let inline = if let Some((reactant, product)) = endpoints {
        // PreOpt writes its own `{stem}_product.xyz` beside the input.
        let product_name = format!("{companion_stem}_product_input.xyz");
        let _ = writeln!(
            text,
            "%neb\n  NEB_End_XYZFile \"{product_name}\"\n  PreOpt true\n  NImages {}",
            settings.neb_images
        );
        files.push(File {
            name: product_name,
            text: xyz::frame(product, &format!("{title} product")),
        });
        if settings.neb_use_guess {
            let ts_name = format!("{companion_stem}_ts.xyz");
            let _ = writeln!(text, "  NEB_TS_XYZFile \"{ts_name}\"");
            files.push(File {
                name: ts_name,
                text: xyz::frame(frame, &format!("{title} TS guess")),
            });
        }
        text.push_str("end\n");
        reactant
    } else {
        frame
    };
    write_extra_blocks(&mut text, &settings.extra);
    write_geometry(&mut text, settings, inline);
    if settings.job == Job::RingCurrent {
        // NMR requests shielding at all nuclei, including C/H-free rings.
        text.push_str("\n%eprnmr\n  Ori = GIAO\nend\n");
    }
    if settings.job == Job::Nmr {
        // The ORCA reader resolves nuclei against coordinates it has already read.
        let present = [(6, "C"), (1, "H")]
            .into_iter()
            .filter(|&(number, _)| inline.numbers.contains(&number));
        if present.clone().next().is_none() {
            return Err(Error::Invalid(
                "The ORCA NMR task needs carbon or hydrogen.".into(),
            ));
        }
        text.push_str("\n%eprnmr\n  Ori = GIAO\n");
        for (_, symbol) in present {
            let _ = writeln!(text, "  Nuclei = all {symbol} {{ shift }}");
        }
        text.push_str("end\n");
    }
    Ok((text, files))
}

// https://www.faccts.de/docs/orca/6.1/manual/contents/essentialelements/basisset.html
// NewGTO leaves the default ECP in place. NewECP replaces it and DelECP
// removes it for an all-electron override.
fn write_metal_basis(text: &mut String, settings: &Settings, frame: &Frame) -> Result<(), Error> {
    let metals = metal_elements(frame.numbers.iter().copied());
    let Some(selection) = MetalBasis::parse(&settings.metal_basis, &metals)? else {
        return Ok(());
    };
    let basis = selection.basis;
    let upper = basis.to_ascii_uppercase();
    let unaugmented = upper.strip_prefix("AUG-").unwrap_or(&upper);
    let recontracted_def2 = is_recontracted_def2(basis);
    let covers: fn(u8) -> bool = match unaugmented {
        "SDD" => {
            let alternative = metal_basis_alternative(&metals);
            return Err(Error::Invalid(format!(
                "ORCA has no SDD valence basis. {alternative}"
            )));
        }
        "LANL2DZ" => orca_lanl2dz_covers,
        "LANL2TZ" => lanl2tz_covers,
        "LANL2TZ(F)" | "LANL08(F)" => lanl2tzf_covers,
        "LANL08" => lanl2dz_covers,
        "SARC-DKH-SVP" | "SARC-ZORA-SVP" => |z| matches!(z, 72..=80),
        "SARC-DKH-TZVP" | "SARC-ZORA-TZVP" | "SARC-DKH-TZVPP" | "SARC-ZORA-TZVPP" => {
            |z| matches!(z, 37..=86 | 89..=103)
        }
        "CC-PVDZ-DK" | "CC-PV5Z-DK" => |z| !past_krypton(z),
        "CC-PVTZ-DK" => |z| matches!(z, 21..=36 | 39..=54 | 72..=86),
        "CC-PVQZ-DK" => |z| matches!(z, 21..=36 | 49..=54 | 81..=86),
        "CC-PVDZ-DK3" | "CC-PVTZ-DK3" | "CC-PVQZ-DK3" => |z| z == 92,
        "VDZP" => |z| z <= 86,
        _ if recontracted_def2 => |z| !past_krypton(z),
        _ if upper.starts_with("ANO-RCC-") => |z| z <= 96,
        _ if is_def2_basis(basis)
            || upper.starts_with("X2C-")
            || upper.starts_with("SAPPORO-DKH3-") =>
        {
            |z| z <= 86
        }
        _ => |_| true,
    };
    let common_covers = common_basis_coverage(Program::Orca, basis);
    let unsupported: Vec<_> = metals
        .iter()
        .copied()
        .filter(|&z| !covers(z) || !common_covers(z))
        .collect();
    if !unsupported.is_empty() {
        let elements = symbols(&unsupported, ", ");
        let alternative = if recontracted_def2 {
            if metals.iter().all(|&z| matches!(z, 37..=86 | 89..=103)) {
                if upper.contains("ZORA-") {
                    "Use SARC-ZORA-TZVP."
                } else {
                    "Use SARC-DKH-TZVP."
                }
            } else {
                "Choose an all-electron basis that covers those elements."
            }
        } else {
            metal_basis_alternative(&metals)
        };
        return Err(Error::Invalid(format!(
            "ORCA: no {basis} for {elements}. {alternative}"
        )));
    }
    let ecp = selection.resolve_ecp(basis_ecp(basis), Program::Orca, &metals)?;
    let extra = &settings.extra;
    let main = orbital_basis(&settings.basis, extra).unwrap_or("def2-SVP");
    let no_ecp = input_keywords(&settings.basis)
        .chain(input_keywords(extra))
        .any(|keyword| keyword.eq_ignore_ascii_case("NoECP"));
    let main_ecp = if no_ecp { None } else { basis_ecp(main) };
    text.push_str("%basis\n");
    for number in metals {
        let element = element_symbol(number);
        let _ = writeln!(text, "  NewGTO {element} \"{basis}\" end");
        if let Some(ecp) = ecp.filter(|ecp| ecp.applies(number)) {
            let ecp = ecp.name_for(Program::Orca);
            let _ = writeln!(text, "  NewECP {element} \"{ecp}\" end");
        } else if main_ecp.is_some_and(|ecp| ecp.applies(number)) {
            let _ = writeln!(text, "  DelECP {element}");
        }
    }
    text.push_str("end\n");
    Ok(())
}

fn metal_basis_alternative(metals: &[u8]) -> &'static str {
    if metals.iter().all(|&z| z <= 86) {
        "Use def2-TZVP."
    } else if metals.iter().copied().all(orca_lanl2dz_covers) {
        "Use LANL2DZ."
    } else {
        "Choose a basis that covers those elements."
    }
}

fn orca_lanl2dz_covers(number: u8) -> bool {
    lanl2dz_covers(number) || matches!(number, 92..=94)
}

fn lanl2tzf_covers(number: u8) -> bool {
    matches!(number, 21..=29 | 39..=47 | 57 | 72..=79)
}

fn lanl2tz_covers(number: u8) -> bool {
    matches!(number, 21..=30 | 39..=48 | 57 | 72..=80)
}

fn basis_ecp(basis: &str) -> Option<Ecp<'static>> {
    let upper = basis.to_ascii_uppercase();
    let basis = upper.strip_prefix("AUG-").unwrap_or(&upper);
    match basis {
        "LANL2DZ" => Some(Ecp::new("HayWadt", orca_lanl2dz_covers)),
        "LANL2TZ" => Some(Ecp::new("HayWadt", lanl2tz_covers)),
        "LANL2TZ(F)" | "LANL08(F)" => Some(Ecp::new("HayWadt", lanl2tzf_covers)),
        "LANL08" => Some(Ecp::new("HayWadt", lanl2dz_covers)),
        "VDZP" => Some(Ecp::new("vDZP-ECP", |z| matches!(z, 5..=86))),
        "CRENBL" => Some(Ecp::new("CRENBL-ECP", |z| z >= 3)),
        "DEF-SV(P)" | "DEF-SVP" | "DEF-TZVP" | "DEF-TZVPP" | "MA-DEF-TZVP" => {
            Some(Ecp::new("def-ECP", |z| matches!(z, 37..=103)))
        }
        basis if basis.starts_with("DHF-") && !basis.contains('/') => {
            let name = if basis.ends_with("-2C") {
                "dhf-ECP-2c"
            } else {
                "dhf-ECP"
            };
            Some(Ecp::new(name, |z| matches!(z, 37..=56 | 72..=86 | 92)))
        }
        "CC-PCVDZ-PP" | "CC-PCVTZ-PP" | "CC-PCVQZ-PP" | "CC-PCV5Z-PP" => {
            Some(Ecp::new("SK-MCDHF-RSC", |z| matches!(z, 20 | 38 | 56 | 88)))
        }
        "CC-PVDZ-PP" | "CC-PVTZ-PP" | "CC-PVQZ-PP" | "CC-PV5Z-PP" | "CC-PWCVDZ-PP"
        | "CC-PWCVTZ-PP" | "CC-PWCVQZ-PP" | "CC-PWCV5Z-PP" => Some(Ecp::new(
            "SK-MCDHF-RSC",
            |z| matches!(z, 20 | 29..=36 | 38..=54 | 56 | 72..=86 | 88 | 92),
        )),
        _ if is_def2_basis(basis) => Some(Ecp::new("def2-ECP", |z| matches!(z, 37..=86))),
        _ => None,
    }
}
