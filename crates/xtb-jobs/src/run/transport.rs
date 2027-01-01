//! Private editor-to-worker report format. One compact JSON line carries the
//! report and array headers, followed by the announced little-endian f64 data.
//! The message boundary replaces the desktop pipe's individual chunk frames.

use super::{Failure, Job, Report};
use reshiki_qcdata::{Beta, MAX_COMPACT_VALUES, MAX_FRAMES, MAX_RUN_EVALUATIONS};
use reshiki_xtb_worker::{
    browser,
    protocol::{self, ArrayName},
};

pub fn encode_report(result: Result<&Report, &Failure>) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec(&result).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    let Ok(report) = result else { return Ok(bytes) };
    for header in &report.computed.arrays {
        for value in report.computed.array_values(header.name) {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    Ok(bytes)
}

pub fn decode_report(job: &Job, bytes: &[u8]) -> Result<Report, Failure> {
    let end = bytes
        .iter()
        .position(|&b| b == b'\n')
        .ok_or_else(|| Failure::crashed("Missing xTB report metadata"))?;
    let (json, payload) = bytes.split_at(end + 1);
    let result: Result<Report, Failure> =
        serde_json::from_slice(json).map_err(|e| Failure::crashed(e.to_string()))?;
    restore(job, result?, payload).map_err(Failure::crashed)
}

fn restore(job: &Job, mut report: Report, mut payload: &[u8]) -> Result<Report, String> {
    let computed = &mut report.computed;
    let atoms = report.positions.len();
    if computed.method != job.method
        || computed.conventions != job.conventions
        || computed.settings.threads != 1
        || computed.settings.charge != job.charge
        || computed.settings.solvent != job.effective_solvent()
        || computed.settings.scf != job.scf
        || atoms != job.numbers.len()
        || computed.vibrations.is_some() != job.frequencies
        || (!job.optimize
            && (report.steps != 0 || !report.path.is_empty() || report.positions != job.positions))
    {
        return Err("The xTB result does not match the requested calculation".into());
    }
    let limit = if computed.vibrations.is_some() {
        browser::MAX_HESSIAN_ATOMS
    } else {
        browser::MAX_ATOMS
    };
    if !(1..=limit).contains(&atoms)
        || report.steps >= MAX_FRAMES
        || report.energies.len() != report.steps + 1
        || report.energies.last() != Some(&report.energy)
        || computed.energy != report.energy
        || computed
            .gradient
            .as_ref()
            .is_some_and(|rows| rows.len() != atoms)
        || (!report.path.is_empty() && report.path.len() != atoms * 3 * report.energies.len())
        || !(1..=MAX_RUN_EVALUATIONS).contains(&report.evaluations.len())
    {
        return Err("Inconsistent xTB report geometry or optimization history".into());
    }

    let mut headers = computed.arrays.iter();
    let mut read = |name, rows: usize, cols: usize| -> Result<Vec<f64>, String> {
        let count = rows
            .checked_mul(cols)
            .filter(|&n| (1..=MAX_COMPACT_VALUES).contains(&n))
            .ok_or("Invalid xTB array size")?;
        let header = headers.next().ok_or("Missing xTB array")?;
        if header.name != name
            || header.shape != [rows as u32, cols as u32]
            || header.chunks != protocol::chunk_count(count)
        {
            return Err("Inconsistent xTB array header".into());
        }
        let (data, rest) = payload
            .split_at_checked(count * 8)
            .ok_or("Truncated xTB array")?;
        payload = rest;
        data.as_chunks::<8>()
            .0
            .iter()
            .map(|&bytes| {
                let value = f64::from_le_bytes(bytes);
                value
                    .is_finite()
                    .then_some(value)
                    .ok_or_else(|| "Non-finite xTB array value".into())
            })
            .collect()
    };
    if let Some(vibrations) = &computed.vibrations {
        let axes = atoms * 3;
        computed.hessian = read(ArrayName::Hessian, axes, axes)?;
        if vibrations.ir_intensities_km_mol.is_some() {
            computed.dipole_derivatives = read(ArrayName::DipoleDerivatives, axes, 3)?;
        }
        let modes = vibrations.frequencies_cm1.len();
        if modes != 0 {
            computed.normal_modes = read(ArrayName::NormalModes, modes, axes)?;
        }
    }
    if let Some(orbitals) = &mut computed.orbitals {
        let rows = orbitals.alpha.rows.len();
        let width = orbitals.alpha.energies_hartree.len();
        if rows != 0 {
            orbitals.alpha.coefficients = read(ArrayName::CoefficientsAlpha, rows, width)?;
            if let Beta::Unrestricted(beta) = &mut orbitals.beta {
                beta.coefficients = read(ArrayName::CoefficientsBeta, rows, width)?;
            }
        }
    }
    if headers.next().is_some() || !payload.is_empty() {
        return Err("Unexpected xTB array or trailing bytes".into());
    }
    Ok(report)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::run::{example_computed, example_engine, solver::tests::job};
    use reshiki_qcdata::{OrbitalSet, Orbitals};
    use reshiki_xtb_worker::protocol::{ArrayHeader, VibrationsReport};

    #[test]
    fn scf_failures_still_offer_retries_in_the_editor() {
        let bytes = encode_report(Err(&Failure::Scf("SCF did not converge".into()))).unwrap();
        assert!(
            matches!(decode_report(&job(), &bytes), Err(Failure::Scf(message)) if message=="SCF did not converge")
        );
    }

    #[test]
    fn report_preserves_vibrations_and_both_spin_channels() {
        let mut computed = example_computed(-5., 3.);
        computed.vibrations = Some(VibrationsReport {
            conventions: "axtb".into(),
            frequencies_cm1: vec![1200.],
            ir_intensities_km_mol: Some(vec![1.]),
            reduced_masses_amu: vec![0.5],
            force_constants_mdyn_per_angstrom: vec![1.],
            masses_amu: vec![1., 1.],
            linear: true,
            point_group: None,
        });
        computed.hessian = vec![0.1; 36];
        computed.dipole_derivatives = vec![0.2; 18];
        computed.normal_modes = vec![0.3; 6];
        let spin = |value| OrbitalSet {
            energies_hartree: vec![-1., 0.],
            occupations: vec![1., 0.],
            symmetries: vec![],
            rows: vec![0],
            coefficients: vec![1., value],
        };
        computed.orbitals = Some(Orbitals {
            basis: None,
            core_electrons: vec![],
            alpha: spin(0.4),
            beta: Beta::Unrestricted(spin(0.5)),
        });
        computed.arrays = [
            (ArrayName::Hessian, [6, 6]),
            (ArrayName::DipoleDerivatives, [6, 3]),
            (ArrayName::NormalModes, [1, 6]),
            (ArrayName::CoefficientsAlpha, [1, 2]),
            (ArrayName::CoefficientsBeta, [1, 2]),
        ]
        .map(|(name, shape)| ArrayHeader {
            name,
            shape,
            chunks: 1,
        })
        .to_vec();
        let report = Report {
            engine: example_engine(),
            evaluations: vec![(&computed).into()],
            computed,
            energy: -5.,
            converged: true,
            positions: vec![[0.; 3], [0., 0., 0.7]],
            steps: 1,
            optimizers: vec![reshiki_optimize::Method::Internal],
            energies: vec![-4.9, -5.],
            path: vec![0.125; 12],
        };
        let mut bytes = encode_report(Ok(&report)).unwrap();
        let mut request = job();
        request.numbers = vec![1, 1];
        request.positions = report.positions.clone();
        request.frequencies = true;
        let decoded = decode_report(&request, &bytes).unwrap();
        assert_eq!(decoded.path, report.path);
        assert_eq!(decoded.optimizers, report.optimizers);
        for header in &report.computed.arrays {
            assert_eq!(
                decoded.computed.array_values(header.name),
                report.computed.array_values(header.name)
            );
        }
        let mut wrong = request.clone();
        wrong.method = protocol::Method::Gfnff;
        assert!(decode_report(&wrong, &bytes).is_err());
        wrong = request.clone();
        wrong.frequencies = false;
        assert!(decode_report(&wrong, &bytes).is_err());
        wrong = request.clone();
        wrong.numbers.push(1);
        assert!(decode_report(&wrong, &bytes).is_err());
        wrong = request.clone();
        wrong.optimize = false;
        assert!(decode_report(&wrong, &bytes).is_err());
        wrong = request.clone();
        wrong.scf.electronic_temperature_k = Some(1000.);
        assert!(decode_report(&wrong, &bytes).is_err());
        wrong = request.clone();
        wrong.solvent = Some(crate::method::solvent(
            protocol::SolventModel::Alpb,
            "water",
        ));
        assert!(decode_report(&wrong, &bytes).is_err());
        bytes.push(0);
        assert!(decode_report(&request, &bytes).is_err());
        bytes.truncate(bytes.len() - 2);
        assert!(decode_report(&request, &bytes).is_err());
    }
}
