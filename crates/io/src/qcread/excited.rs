//! Shared conventions for reading electronic excitations.

use reshiki_qcdata::{Beta, ExcitedState, Frame, OrbitalRef, Orbitals, Spin};

use super::Error;

pub(super) fn warn_state_specific_solvation(warnings: &mut Vec<String>, index: u32) {
    warnings.push(format!(
        "Job {}: The output requests or reports a state-specific solvent correction. The linear-response energies are shown.",
        index + 1
    ));
}

pub(super) fn finite(word: &str) -> Option<f64> {
    let value = if word.contains(['d', 'D']) {
        word.replace(['d', 'D'], "E").parse::<f64>()
    } else {
        word.parse::<f64>()
    }
    .ok()?;
    value.is_finite().then_some(value)
}

pub(super) fn orbital(word: &str, one_based: bool) -> Option<OrbitalRef> {
    let (number, spin) = if let Some(number) = word.strip_suffix(['A', 'a']) {
        (number, Some(Spin::Alpha))
    } else if let Some(number) = word.strip_suffix(['B', 'b']) {
        (number, Some(Spin::Beta))
    } else {
        (word, None)
    };
    Some(OrbitalRef {
        index: number
            .parse::<u32>()
            .ok()?
            .checked_sub(u32::from(one_based))?,
        spin,
        row: None,
    })
}

/// Canonical orbital rows in source order, one vector per channel.
#[derive(Default)]
pub(super) struct OrbitalOrder {
    pub alpha: Vec<u32>,
    pub beta: Vec<u32>,
}

pub(super) fn source_order(indices: impl ExactSizeIterator<Item = usize>) -> Vec<u32> {
    let mut order = vec![0; indices.len()];
    for (row, source) in indices.enumerate() {
        if let Some(index) = order.get_mut(source) {
            *index = row as u32;
        }
    }
    order
}

impl OrbitalOrder {
    pub fn assign(&self, states: &mut [ExcitedState]) {
        for config in states
            .iter_mut()
            .flat_map(|state| &mut state.configurations)
        {
            for orbital in [&mut config.from, &mut config.to] {
                orbital.row = self.row(*orbital).filter(|&row| row != orbital.index);
            }
        }
    }
    fn row(&self, orbital: OrbitalRef) -> Option<u32> {
        let order = match orbital.spin {
            Some(Spin::Beta) if !self.beta.is_empty() => &self.beta,
            _ => &self.alpha,
        };
        order.get(orbital.index as usize).copied()
    }
}

/// Pair only the default result: a same-stem checkpoint represents the final job.
/// `truncated_print`: the program may print only some orbital energies
/// (ORCA prints the occupied levels and ten virtuals by default).
pub(super) fn pair(
    file: &mut super::QcFile,
    path: &std::path::Path,
    extensions: &[&str],
    truncated_print: bool,
) {
    let Some(job) = file.default_job().and_then(|i| file.jobs.get_mut(i)) else {
        return;
    };
    let Some(frame) = job.result_step().map(|step| step.frame.clone()) else {
        return;
    };
    let Some(result) = job.result.as_mut().filter(|r| !r.excited_states.is_empty()) else {
        return;
    };
    for extension in extensions {
        let candidate = path.with_extension(extension);
        match companion(&candidate, &frame) {
            Ok(Some((orbitals, order))) => {
                match compare_orbitals(
                    result.orbitals.as_ref(),
                    &orbitals,
                    &order,
                    &result.excited_states,
                    truncated_print,
                ) {
                    Ok(note) => {
                        if let Some(note) = note {
                            file.warnings.push(companion_note(&candidate, note));
                        }
                        order.assign(&mut result.excited_states);
                        result.orbitals = Some(orbitals);
                        break;
                    }
                    Err(error) => warn_companion(&mut file.warnings, &candidate, &error),
                }
            }
            Ok(None) => {}
            Err(error) => warn_companion(&mut file.warnings, &candidate, &error),
        }
    }
}

/// Read each state's NTO shapes from ORCA's `<stem>.s<N>.molden` (written by
/// `orca_2mkl <stem>.s<N>.nto <stem>.s<N>.molden -molden -anyorbs`), when the
/// output printed the state's NTO pairs and the result has the same basis.
pub(super) fn pair_ntos(file: &mut super::QcFile, path: &std::path::Path) {
    let Some(job) = file.default_job().and_then(|i| file.jobs.get_mut(i)) else {
        return;
    };
    let Some(frame) = job.result_step().map(|step| step.frame.clone()) else {
        return;
    };
    let Some(result) = job.result.as_mut() else {
        return;
    };
    let Some(basis) = result.orbitals.as_ref().and_then(|o| o.basis.as_ref()) else {
        return;
    };
    for state in &mut result.excited_states {
        if state.ntos.is_empty() {
            continue;
        }
        for extension in ["molden.input", "molden"] {
            let candidate = path.with_extension(format!("s{}.{extension}", state.index));
            match nto_rows(&candidate, &frame, basis, state) {
                Ok(Some(rows)) => {
                    for (nto, coefficients) in state.ntos.iter_mut().zip(rows) {
                        nto.coefficients = coefficients;
                    }
                    break;
                }
                Ok(None) => {}
                Err(error) => warn_companion(&mut file.warnings, &candidate, &error),
            }
        }
    }
}

/// The hole and electron coefficients of each pair the panel shows (empty
/// for the rest) from an NTO Molden file at the output's geometry and in
/// its basis. ORCA numbers NTOs in file order, and a hole's occupation is
/// its pair's printed `n`: the file must hold this state's NTOs, not another
/// state's, and every spin channel the pairs use.
fn nto_rows(
    path: &std::path::Path,
    frame: &Frame,
    basis: &reshiki_qcdata::BasisSet,
    state: &ExcitedState,
) -> Result<Option<Vec<Vec<f64>>>, Error> {
    // Printed with six decimals in the file, eight in the output.
    const OCCUPATION_TOLERANCE: f64 = 1e-5;
    let Some(bytes) = read_companion(path)? else {
        return Ok(None);
    };
    let (occupations, text) = nto_occupations(&String::from_utf8_lossy(&bytes));
    let mut order = OrbitalOrder::default();
    let file = super::read_with_order(&path.to_string_lossy(), text.as_bytes(), &mut order)?;
    let Some(job) = file.jobs.into_iter().next() else {
        return Ok(None);
    };
    let other = job
        .result_step()
        .ok_or_else(|| Error::Invalid("It has no geometry".into()))?;
    if !same_geometry(frame, &other.frame) {
        return Err(Error::Invalid(
            "Its geometry differs from the output".into(),
        ));
    }
    let orbitals = job
        .result
        .and_then(|r| r.orbitals)
        .filter(|o| o.basis.as_ref() == Some(basis))
        .ok_or_else(|| Error::Invalid("Its basis differs from the output's orbitals".into()))?;
    let beta = |o: OrbitalRef| o.spin == Some(Spin::Beta);
    if state.ntos.iter().any(|n| beta(n.hole) || beta(n.electron))
        && !matches!(orbitals.beta, Beta::Unrestricted(_))
    {
        return Err(Error::Invalid(
            "It has no beta NTOs for the output's beta pairs".into(),
        ));
    }
    if !state.ntos.iter().all(|nto| {
        let channel = if beta(nto.hole) {
            &occupations.1
        } else {
            &occupations.0
        };
        channel
            .get(nto.hole.index as usize)
            .is_some_and(|n| (n - nto.weight).abs() <= OCCUPATION_TOLERANCE)
    }) {
        return Err(Error::Invalid(format!(
            "Its NTO weights differ from state {}'s in the output",
            state.index
        )));
    }
    let n = basis
        .shells
        .iter()
        .map(reshiki_qcdata::Shell::n_functions)
        .sum::<usize>();
    let row = |orbital: OrbitalRef| {
        let set = match (&orbitals.beta, orbital.spin) {
            (Beta::Unrestricted(beta), Some(Spin::Beta)) => beta,
            _ => &orbitals.alpha,
        };
        let row = order.row(orbital).unwrap_or(orbital.index);
        let at = set.rows.binary_search(&row).ok()?;
        set.coefficients.get(at * n..(at + 1) * n)
    };
    state
        .ntos
        .iter()
        .map(|nto| {
            if state.nto_share(nto) < reshiki_qcdata::NTO_SHOWN_SHARE {
                return Some(Vec::new());
            }
            Some([row(nto.hole)?, row(nto.electron)?].concat())
        })
        .collect::<Option<Vec<_>>>()
        .map(Some)
        .ok_or_else(|| Error::Invalid("It lacks an NTO the output names".into()))
}

/// The `Occup=` values of a Molden file in file order, alpha then beta, and
/// its text with them zeroed. NTO occupations are the pairs' weights, which
/// can exceed the one electron per spin the Molden reader allows an MO.
fn nto_occupations(text: &str) -> ((Vec<f64>, Vec<f64>), String) {
    let mut occupations = (Vec::new(), Vec::new());
    let mut beta = false;
    let mut lines = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(spin) = trimmed.strip_prefix("Spin=") {
            beta = spin.trim().eq_ignore_ascii_case("beta");
        } else if let Some(value) = trimmed.strip_prefix("Occup=") {
            let channel = if beta {
                &mut occupations.1
            } else {
                &mut occupations.0
            };
            channel.push(finite(value.trim()).unwrap_or(f64::NAN));
            lines.push(" Occup= 0.0");
            continue;
        }
        lines.push(line);
    }
    (occupations, lines.join("\n"))
}

fn warn_companion(warnings: &mut Vec<String>, path: &std::path::Path, error: &Error) {
    warnings.push(companion_note(path, &error.to_string()));
}

fn companion_note(path: &std::path::Path, note: &str) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    format!("Orbital companion {}: {note}", name.to_string_lossy())
}

/// A companion file's bytes, or `None` when there is no such file.
fn read_companion(path: &std::path::Path) -> Result<Option<Vec<u8>>, Error> {
    use std::io::{ErrorKind, Read};
    let invalid = |error: std::io::Error| Error::Invalid(error.to_string());
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => {
            return Err(Error::Invalid("The companion is not a regular file".into()));
        }
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(invalid(error)),
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .map_err(invalid)?
        .take(super::MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(invalid)?;
    Ok(Some(bytes))
}

fn companion(
    path: &std::path::Path,
    frame: &Frame,
) -> Result<Option<(Orbitals, OrbitalOrder)>, Error> {
    let Some(bytes) = read_companion(path)? else {
        return Ok(None);
    };
    let mut order = OrbitalOrder::default();
    let file = super::read_with_order(&path.to_string_lossy(), &bytes, &mut order)?;
    let Some(mut job) = file.jobs.into_iter().next() else {
        return Ok(None);
    };
    let other = job
        .result_step()
        .ok_or_else(|| Error::Invalid("It has no result geometry".into()))?;
    let other = &other.frame;
    if (frame.charge, frame.multiplicity) != (other.charge, other.multiplicity) {
        return Err(Error::Invalid(
            "Its charge or multiplicity differs from the output".into(),
        ));
    }
    if !same_geometry(frame, other) {
        return Err(Error::Invalid(
            "Its geometry differs from the output".into(),
        ));
    }
    let orbitals = job.result.take().and_then(|r| r.orbitals).ok_or_else(|| {
        Error::Invalid("It has no orbital energies to match against the output".into())
    })?;
    if order.alpha.len() != orbitals.alpha.energies_hartree.len()
        || matches!(&orbitals.beta, Beta::Unrestricted(beta)
            if order.beta.len() != beta.energies_hartree.len())
    {
        return Err(Error::Invalid("Its orbital numbering is incomplete".into()));
    }
    orbitals.validate(frame)?;
    Ok(Some((orbitals, order)))
}

/// The same atoms at the same positions. Isotopes count only when both
/// files name them: a Gaussian log has none, while its checkpoint does.
fn same_geometry(a: &Frame, b: &Frame) -> bool {
    let named = |f: &Frame| f.isotopes.iter().any(|&i| i != 0);
    a.numbers == b.numbers
        && (!named(a)
            || !named(b)
            || (0..a.numbers.len()).all(|i| {
                a.isotopes.get(i).copied().unwrap_or_default()
                    == b.isotopes.get(i).copied().unwrap_or_default()
            }))
        && a.positions_angstrom
            .iter()
            .flatten()
            .zip(b.positions_angstrom.iter().flatten())
            .all(|(x, y)| (x - y).abs() <= 2e-6)
}

fn beta_energies(orbitals: &Orbitals) -> Option<&[f64]> {
    match &orbitals.beta {
        Beta::Unrestricted(beta) => Some(&beta.energies_hartree),
        _ => None,
    }
}

/// Check a companion against the orbital energies the output printed. With
/// `truncated_print` (ORCA's default prints the occupied levels and the first
/// ten virtuals), the printed levels must match the companion's lowest ones,
/// and an output that printed none is matched by geometry, charge and
/// multiplicity, with that note. Otherwise every level must be printed and
/// match. Either way, every printed pair must exist in the companion, in its
/// own spin channel.
fn compare_orbitals(
    output: Option<&Orbitals>,
    companion: &Orbitals,
    order: &OrbitalOrder,
    states: &[ExcitedState],
    truncated_print: bool,
) -> Result<Option<&'static str>, Error> {
    // Gaussian prints five decimals in the log. ORCA's E(Eh) column prints six.
    const TOLERANCE_HARTREE: f64 = 1e-4;
    let close = |a: f64, b: f64| (a - b).abs() <= TOLERANCE_HARTREE;
    let pairs = || {
        states
            .iter()
            .flat_map(|state| &state.configurations)
            .flat_map(|configuration| [configuration.from, configuration.to])
    };
    if matches!(companion.beta, Beta::Restricted)
        && pairs().any(|orbital| orbital.spin == Some(Spin::Beta))
    {
        return Err(Error::Invalid(
            "It has no beta orbitals for the output's beta pairs".into(),
        ));
    }
    let printed = output.filter(|o| !o.alpha.energies_hartree.is_empty());
    let note = match printed {
        None if truncated_print => Some(
            "matched by geometry, charge and multiplicity only · the output prints no orbital energies",
        ),
        None => {
            return Err(Error::Invalid(
                "The output has no orbital energies to verify this companion".into(),
            ));
        }
        Some(_) => None,
    };
    let energy = |orbitals: &Orbitals, spin: Option<Spin>, row: u32| {
        let alpha = orbitals.alpha.energies_hartree.as_slice();
        let levels = match spin {
            Some(Spin::Beta) => beta_energies(orbitals).unwrap_or(alpha),
            _ => alpha,
        };
        levels.get(row as usize).copied()
    };
    let Some(output) = printed else {
        // Nothing to compare: each pair must still name a companion orbital.
        return if pairs().all(|orbital| {
            order
                .row(orbital)
                .and_then(|row| energy(companion, orbital.spin, row))
                .is_some()
        }) {
            Ok(note)
        } else {
            Err(Error::Invalid(
                "The output's transition pairs name orbitals it does not have".into(),
            ))
        };
    };
    for (spin, output, companion) in [
        (
            "alpha",
            Some(output.alpha.energies_hartree.as_slice()),
            Some(companion.alpha.energies_hartree.as_slice()),
        ),
        ("beta", beta_energies(output), beta_energies(companion)),
    ] {
        match (output, companion) {
            (None, None) => {}
            (Some(a), Some(b)) if a.len() == b.len() || truncated_print && a.len() < b.len() => {
                if !a.iter().zip(b).all(|(&a, &b)| close(a, b)) {
                    return Err(Error::Invalid(format!(
                        "Its {spin} orbital energies differ from the output"
                    )));
                }
            }
            _ => {
                return Err(Error::Invalid(format!(
                    "Its {spin} orbital count differs from the output"
                )));
            }
        }
    }

    // Sorted spectra alone cannot detect a different source ordering. Check the
    // orbital energies at the indices actually used by the transition pairs.
    for orbital in states
        .iter()
        .flat_map(|state| &state.configurations)
        .flat_map(|configuration| [configuration.from, configuration.to])
    {
        let reported = energy(output, orbital.spin, orbital.row_index());
        let paired = order
            .row(orbital)
            .and_then(|row| energy(companion, orbital.spin, row));
        // A virtual past the printed ones has nothing to compare with.
        let matches = match (reported, paired) {
            (Some(a), Some(b)) => close(a, b),
            (None, Some(_)) => truncated_print,
            _ => false,
        };
        if !matches {
            return Err(Error::Invalid(
                "Its orbital energies at the printed transition indices differ from the output"
                    .into(),
            ));
        }
    }
    Ok(note)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isotopes_count_only_when_both_files_name_them() {
        let frame = |isotopes: Vec<u16>| Frame {
            numbers: vec![8, 1, 1],
            positions_angstrom: vec![[0., 0., 0.], [0.96, 0., 0.], [-0.24, 0.93, 0.]],
            isotopes,
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        };
        // A log without isotopes and a checkpoint of heavy water.
        assert!(same_geometry(&frame(vec![]), &frame(vec![0, 2, 2])));
        assert!(same_geometry(&frame(vec![0, 0, 0]), &frame(vec![0, 2, 2])));
        // Both name isotopes: they must agree.
        assert!(!same_geometry(&frame(vec![0, 1, 2]), &frame(vec![0, 2, 2])));
    }
}
