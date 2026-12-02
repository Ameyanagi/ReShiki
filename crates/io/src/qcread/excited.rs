//! Shared conventions for reading electronic excitations.

use reshiki_qcdata::{ExcitedState, OrbitalRef, Spin};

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
                let order = match orbital.spin {
                    Some(Spin::Beta) if !self.beta.is_empty() => &self.beta,
                    _ => &self.alpha,
                };
                orbital.row = order
                    .get(orbital.index as usize)
                    .copied()
                    .filter(|&row| row != orbital.index);
            }
        }
    }
}

/// Pair only the default result: a same-stem checkpoint represents the final job.
pub(super) fn pair(file: &mut super::QcFile, path: &std::path::Path, extensions: &[&str]) {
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
                order.assign(&mut result.excited_states);
                result.orbitals = Some(orbitals);
                break;
            }
            Ok(None) => {}
            Err(error) => {
                let name = candidate.file_name().unwrap_or(candidate.as_os_str());
                file.warnings.push(format!(
                    "Orbital companion {}: {error}",
                    name.to_string_lossy()
                ));
            }
        }
    }
}

fn companion(
    path: &std::path::Path,
    frame: &reshiki_qcdata::Frame,
) -> Result<Option<(reshiki_qcdata::Orbitals, OrbitalOrder)>, super::Error> {
    use std::io::{ErrorKind, Read};
    let invalid = |error: std::io::Error| super::Error::Invalid(error.to_string());
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => {
            return Err(super::Error::Invalid(
                "The companion is not a regular file".into(),
            ));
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
    let mut order = OrbitalOrder::default();
    let file = super::read_with_order(&path.to_string_lossy(), &bytes, &mut order)?;
    let Some(mut job) = file.jobs.into_iter().next() else {
        return Ok(None);
    };
    if !job
        .result_step()
        .is_some_and(|step| same_frame(frame, &step.frame))
    {
        return Err(super::Error::Invalid(
            "Its geometry or electronic state differs from the output".into(),
        ));
    }
    let Some(orbitals) = job.result.take().and_then(|r| r.orbitals) else {
        return Ok(None);
    };
    if order.alpha.len() != orbitals.alpha.energies_hartree.len()
        || matches!(&orbitals.beta, reshiki_qcdata::Beta::Unrestricted(beta)
            if order.beta.len() != beta.energies_hartree.len())
    {
        return Err(super::Error::Invalid(
            "Its orbital numbering is incomplete".into(),
        ));
    }
    orbitals.validate(frame)?;
    Ok(Some((orbitals, order)))
}

fn same_frame(a: &reshiki_qcdata::Frame, b: &reshiki_qcdata::Frame) -> bool {
    a.charge == b.charge
        && a.multiplicity == b.multiplicity
        && a.numbers == b.numbers
        && (0..a.numbers.len()).all(|i| {
            a.isotopes.get(i).copied().unwrap_or_default()
                == b.isotopes.get(i).copied().unwrap_or_default()
        })
        && a.positions_angstrom
            .iter()
            .flatten()
            .zip(b.positions_angstrom.iter().flatten())
            .all(|(x, y)| (x - y).abs() <= 2e-6)
}
