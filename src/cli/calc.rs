//! CLI-only calculation sessions call the xTB worker directly.

#[cfg(any(feature = "xtb", test))]
pub(super) struct Geometry {
    pub(super) numbers: Vec<u8>,
    pub(super) positions: Vec<[f64; 3]>,
}

/// Read exactly the first plain XYZ frame without rounding its coordinates.
#[cfg(any(feature = "xtb", test))]
pub(super) fn xyz(input: impl std::io::BufRead) -> Result<Geometry, String> {
    let mut lines = input
        .lines()
        .map(|line| line.map_err(|error| format!("cannot read XYZ: {error}")));
    let count = lines
        .next()
        .transpose()?
        .and_then(|line| line.trim().parse::<usize>().ok())
        .filter(|count| (1..=reshiki_xtb_worker::protocol::MAX_ATOMS).contains(count))
        .ok_or("the first XYZ line must be an atom count from 1 to 500")?;
    lines
        .next()
        .transpose()?
        .ok_or("the XYZ comment line is missing")?;
    let mut numbers = Vec::with_capacity(count);
    let mut positions = Vec::with_capacity(count);
    for atom in 0..count {
        let row = atom + 3;
        let line = lines
            .next()
            .transpose()?
            .ok_or_else(|| format!("XYZ ends before atom {} of {count}", atom + 1))?;
        let mut columns = line.split_whitespace();
        let symbol = columns
            .next()
            .ok_or_else(|| format!("XYZ line {row} needs an element and three coordinates"))?;
        let number = crate::chemistry::ELEMENTS
            .iter()
            .enumerate()
            .skip(1)
            .find_map(|(number, element)| {
                element
                    .symbol
                    .eq_ignore_ascii_case(symbol)
                    .then_some(number)
            })
            .and_then(|number| u8::try_from(number).ok())
            .ok_or_else(|| format!("XYZ line {row}: `{symbol}` is not an element symbol"))?;
        let coordinate = |value: Option<&str>| {
            value
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| value.is_finite())
                .ok_or_else(|| format!("XYZ line {row} needs three finite coordinates"))
        };
        let position = [
            coordinate(columns.next())?,
            coordinate(columns.next())?,
            coordinate(columns.next())?,
        ];
        if columns.next().is_some() {
            return Err(format!("XYZ line {row} must have exactly four columns"));
        }
        numbers.push(number);
        positions.push(position);
    }
    Ok(Geometry { numbers, positions })
}

#[cfg(any(feature = "xtb", test))]
pub(super) fn read_xyz(path: &std::path::Path) -> Result<Geometry, String> {
    use std::{
        fs::File,
        io::{BufReader, Read},
    };

    let file_error = |error| format!("cannot read {}: {error}", path.display());
    if !std::fs::metadata(path).map_err(file_error)?.is_file() {
        return Err(format!("{} is not a regular XYZ file", path.display()));
    }
    let file = File::open(path).map_err(file_error)?;
    let limit = reshiki_agent::ops::budget::Budgets::default().max_text_bytes;
    let mut frame = BufReader::new(file).take(limit as u64 + 1);
    let geometry = xyz(&mut frame)?;
    if frame.limit() == 0 {
        return Err(format!("the first XYZ frame exceeds {limit} bytes"));
    }
    Ok(geometry)
}

#[cfg(feature = "xtb")]
pub(super) fn run(
    command: super::args::Calc,
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> Result<(), super::host::CliError> {
    use super::host::CliError;
    use reshiki_xtb_worker::{
        client::{Cancel, Limits, Session},
        protocol::{Compute, HessianRequest, Open, OrbitalOutput, ThermoRequest, Units},
    };
    use serde_json::json;

    let geometry = read_xyz(&command.file).map_err(CliError::Failed)?;
    if let Some(request) = &command.cube {
        // The worker infers unpaired electrons from the electron count's parity.
        let electrons =
            geometry.numbers.iter().map(|&z| i64::from(z)).sum::<i64>() - i64::from(command.charge);
        let open_shell = command.uhf.map_or(electrons % 2 != 0, |uhf| uhf > 0);
        let bytes = super::cube::preflight(
            &request.dir,
            &request.orbitals,
            request.spacing,
            &geometry.positions,
            open_shell,
        )
        .map_err(CliError::Failed)?;
        let _ = writeln!(
            err,
            "reshiki: writing cube files in {}, about {:.1} MB",
            request.dir.display(),
            bytes as f64 / 1e6
        );
    }
    let executable = std::env::current_exe().map_err(|error| {
        CliError::Failed(format!("cannot locate the xTB worker executable: {error}"))
    })?;
    let limits = Limits::default();
    let open = Open {
        numbers: geometry.numbers,
        positions: geometry.positions,
        units: Units::Angstrom,
        charge: command.charge,
        uhf: command.uhf,
        method: command.method,
        conventions: command.conventions,
        solvent: command.solvent,
        scf: command.scf.unwrap_or_default(),
        gfnff: None,
        threads: command.threads,
        heap_bytes: limits.heap_bytes,
    };
    fn failed(error: impl std::fmt::Display) -> CliError {
        CliError::Failed(error.to_string())
    }
    fn calculation_error(error: reshiki_xtb_worker::client::Error) -> CliError {
        match error {
            reshiki_xtb_worker::client::Error::Unsupported(message) => CliError::Failed(message),
            error => failed(error),
        }
    }
    let cancel = Cancel::default();
    let (mut session, hello) =
        Session::start(&executable, limits, &cancel).map_err(calculation_error)?;
    session.open(&open, &cancel).map_err(calculation_error)?;
    let computed = session
        .compute(
            &Compute {
                positions: None,
                units: Units::Angstrom,
                gradient: command.gradient || command.task == super::args::CalcTask::Gradient,
                hessian: (command.task == super::args::CalcTask::Hessian).then(|| HessianRequest {
                    thermo: ThermoRequest {
                        temperature_k: command.thermo_temperature_k,
                        ..ThermoRequest::default()
                    },
                    ..HessianRequest::default()
                }),
                bond_orders: command.bond_orders,
                orbitals: if command.task == super::args::CalcTask::Orbitals {
                    OrbitalOutput::All
                } else {
                    OrbitalOutput::None
                },
            },
            &cancel,
        )
        .map_err(calculation_error)?;
    session.close(&cancel).map_err(calculation_error)?;
    let serde_json::Value::Object(mut result) = serde_json::to_value(&computed).map_err(failed)?
    else {
        return Err(CliError::Failed(
            "the xTB worker returned no result object".into(),
        ));
    };
    result.insert("engine".into(), json!(hello.engine));
    for array in &computed.arrays {
        let name = serde_json::to_value(array.name).map_err(failed)?;
        let name = name
            .as_str()
            .ok_or_else(|| CliError::Failed("invalid xTB array name".into()))?;
        result.insert(
            name.into(),
            json!({
                "shape": array.shape,
                "values": computed.array_values(array.name),
            }),
        );
    }
    if let Some(request) = &command.cube {
        let orbitals = computed
            .orbitals
            .as_ref()
            .ok_or_else(|| failed("the xTB worker returned no orbitals"))?;
        let method = match command.method {
            reshiki_xtb_worker::protocol::Method::Gfn2 => "GFN2-xTB",
            reshiki_xtb_worker::protocol::Method::Gxtb => "g-xTB",
            reshiki_xtb_worker::protocol::Method::Gfnff => "GFN-FF",
        };
        let cubes = super::cube::write(
            &request.dir,
            (&open.numbers, &open.positions),
            orbitals,
            &request.orbitals,
            request.spacing,
            method,
            err,
        )
        .map_err(CliError::Failed)?;
        let listed: Vec<_> = cubes
            .iter()
            .map(|cube| {
                json!({
                    "file": request.dir.join(&cube.file).to_string_lossy(),
                    "orbital": cube.orbital,
                    "spin": cube.spin,
                    "number": cube.number,
                    "energy_ev": cube.energy_ev,
                    "spacing_bohr": cube.spacing_bohr,
                    "points": cube.points,
                })
            })
            .collect();
        result.insert("cubes".into(), json!(listed));
    }
    writeln!(out, "{}", serde_json::Value::Object(result)).map_err(CliError::Stdout)?;
    if computed.near_degenerate {
        let _ = writeln!(
            err,
            "reshiki: Near-degenerate electronic structure: results can differ between computers. Try a higher electronic temperature or more unpaired electrons."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_first_frame_without_rounding_or_later_frame_validation() {
        let geometry = xyz(
            b"3\nwater\nO 0 0 0\nH 0.9584 0 0\nH -0.2396 0.9271 0\ninvalid later frame: \xFF"
                .as_slice(),
        )
        .unwrap();
        assert_eq!(geometry.numbers, [8, 1, 1]);
        assert_eq!(
            geometry.positions,
            [[0., 0., 0.], [0.9584, 0., 0.], [-0.2396, 0.9271, 0.]]
        );
    }

    #[test]
    fn reads_element_symbols_without_ascii_case_sensitivity() {
        let geometry = xyz(b"3\ncase variants\nh 0 0 0\nCL 1 0 0\ncl 2 0 0\n".as_slice()).unwrap();
        assert_eq!(geometry.numbers, [1, 17, 17]);
    }

    #[test]
    fn rejects_invalid_or_truncated_first_frames() {
        for text in [
            "",
            "0\ncomment\n",
            "501\ncomment\n",
            "1",
            "2\ncomment\nH 0 0 0\n",
            "1\ncomment\nXx 0 0 0\n",
            "1\ncomment\n* 0 0 0\n",
            "1\ncomment\nH 0 0\n",
            "1\ncomment\nH NaN 0 0\n",
            "1\ncomment\nH 0 inf 0\n",
            "1\ncomment\nH 0 0 1e999\n",
            "1\ncomment\nH 0 0 0 extra\n",
            "1\ncomment\n\n",
        ] {
            assert!(xyz(text.as_bytes()).is_err(), "{text:?}");
        }
    }
}
