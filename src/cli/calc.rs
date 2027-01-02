//! CLI-only calculation sessions call the xTB worker directly.

#[cfg(any(feature = "xtb", feature = "mlip", test))]
pub(super) struct Geometry {
    pub(super) numbers: Vec<u8>,
    pub(super) positions: Vec<[f64; 3]>,
}

/// Read exactly the first plain XYZ frame without rounding its coordinates.
#[cfg(any(feature = "xtb", feature = "mlip", test))]
pub(super) fn xyz(input: impl std::io::BufRead) -> Result<Geometry, String> {
    let mut lines = input
        .lines()
        .map(|line| line.map_err(|error| format!("cannot read XYZ: {error}")));
    let max = reshiki_xtb_worker::protocol::MAX_ATOMS;
    let count = lines
        .next()
        .transpose()?
        .and_then(|line| line.trim().parse::<usize>().ok())
        .filter(|count| (1..=max).contains(count))
        .ok_or_else(|| format!("the first XYZ line must be an atom count from 1 to {max}"))?;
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

#[cfg(any(feature = "xtb", feature = "mlip", test))]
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
    use serde_json::json;

    let (computed, hello, geometry) = compute(&command, err)?;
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
    let frame = crate::qcdata::Frame {
        numbers: geometry.numbers,
        positions_angstrom: geometry.positions,
        isotopes: vec![],
        masses_amu: vec![],
        charge: computed.settings.charge,
        multiplicity: computed.settings.uhf + 1,
        drawing_atoms: vec![],
    };
    if command.localize {
        let orbitals = computed
            .orbitals
            .clone()
            .ok_or_else(|| failed("the xTB worker returned no orbitals"))?;
        let cutoff = (command.scf.clone().unwrap_or_default())
            .primitive_cutoff(command.method, command.conventions);
        result.insert("ibos".into(), ibos(&frame, orbitals, cutoff));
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
            reshiki_xtb_worker::protocol::Method::Mlip => "ML Potential",
        };
        let (cubes, grid) = super::cube::write(
            request,
            &frame,
            orbitals,
            // Each node is independent, so every CPU gives the same cube.
            command.threads.map_or(usize::MAX, |n| n as usize),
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
        if let Some(grid) = grid {
            for (key, file, unit) in [
                ("density_cube", super::cube::DENSITY_FILE, "bohr^-3"),
                ("esp_cube", super::cube::ESP_FILE, "hartree/e"),
            ] {
                let mut entry = json!({
                    "file": request.dir.join(file).to_string_lossy(),
                    "unit": unit,
                    "spacing_bohr": grid.spacing_bohr,
                    "points": grid.points,
                });
                if file == super::cube::ESP_FILE
                    && let Some(entry) = entry.as_object_mut()
                {
                    entry.extend([
                        (
                            "exact_density_min".into(),
                            json!(super::cube::EXACT_DENSITY),
                        ),
                        (
                            "fill".into(),
                            json!(
                                if grid.exact_nodes == grid.points.iter().product::<usize>() {
                                    "exact"
                                } else {
                                    "interpolated"
                                }
                            ),
                        ),
                        ("exact_nodes".into(), json!(grid.exact_nodes)),
                    ]);
                }
                result.insert(key.into(), entry);
            }
        }
    }
    writeln!(out, "{}", serde_json::Value::Object(result)).map_err(CliError::Stdout)?;
    if computed.near_degenerate {
        let _ = writeln!(err, "{NEAR_DEGENERATE}");
    }
    Ok(())
}

/// `calc --localize ibo`: the localized orbitals of `frame` and each occupied
/// MO's squared overlaps with those of its spin. A failed localization is a
/// warning with empty lists, so the canonical result still prints.
#[cfg(feature = "xtb")]
fn ibos(
    frame: &crate::qcdata::Frame,
    orbitals: crate::qcdata::Orbitals,
    primitive_cutoff: f64,
) -> serde_json::Value {
    use crate::path_orbitals::{localized::named, report::names};
    use crate::qcdata::{Spin, walsh};
    use serde_json::json;

    let columns = crate::orbital_levels::columns(&orbitals);
    let names = names(&frame.numbers);
    let symbols: Vec<_> = names.iter().map(|n| n.symbol).collect();
    let xyz = &frame.positions_angstrom;
    let localized = walsh::OrbitalFrame::from_worker(0, 0., frame, orbitals)
        .and_then(|f| walsh::localize_geometry(f, xyz, &symbols, primitive_cutoff));
    let method =
        "IBO-style: Pipek–Mezey (fourth power) on Löwdin populations of the xTB valence basis";
    let l = match localized {
        Ok(l) => l,
        Err(error) => {
            return json!({"method": method, "warning": error.to_string(), "orbitals": [], "mo_weights": []});
        }
    };
    let orbitals: Vec<_> = (l.orbitals.iter().enumerate())
        .map(|(index, o)| {
            json!({
                "index": index,
                "spin": o.spin,
                "occupation": o.occupation,
                "kind": o.character.kind,
                "atoms": o.character.atoms.iter().map(|a| a + 1).collect::<Vec<_>>(),
                "label": named(&o.character, &names),
                "populations": o.populations,
                "coefficients": o.coefficients,
            })
        })
        .collect();
    let mo_weights: Vec<_> = (l.makeup.iter())
        .filter_map(|m| {
            // One column for a closed shell, else α then β.
            let column = columns.get(usize::from(m.spin == Some(Spin::Beta)))?;
            Some(json!({
                "mo": m.mo,
                "spin": m.spin,
                "label": column.name(m.mo),
                "ibo_weights": m.weights.iter().map(|w| (w * 1e6).round() / 1e6).collect::<Vec<_>>(),
                "degenerate_with": column.group(m.mo).filter(|&i| i != m.mo).collect::<Vec<_>>(),
            }))
        })
        .collect();
    json!({"method": method, "warning": null, "orbitals": orbitals, "mo_weights": mo_weights})
}

#[cfg(feature = "xtb")]
pub(super) const NEAR_DEGENERATE: &str = "reshiki: Near-degenerate electronic structure: results can differ between computers. Try a higher electronic temperature or more unpaired electrons.";

#[cfg(feature = "xtb")]
pub(super) fn compute(
    command: &super::args::Calc,
    err: &mut dyn std::io::Write,
) -> Result<
    (
        reshiki_xtb_worker::protocol::Computed,
        reshiki_xtb_worker::protocol::Hello,
        Geometry,
    ),
    super::host::CliError,
> {
    use super::host::CliError;
    use reshiki_xtb_worker::{
        client::{Cancel, Limits, Session},
        protocol::{Compute, HessianRequest, Open, OrbitalOutput, ThermoRequest, Units},
    };

    let geometry = read_xyz(&command.file).map_err(CliError::Failed)?;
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
        solvent: command.solvent.clone(),
        scf: command.scf.clone().unwrap_or_default(),
        gfnff: None,
        mlip: None,
        threads: command.threads.unwrap_or(1),
        heap_bytes: limits.heap_bytes,
    };
    fn calculation_error(error: reshiki_xtb_worker::client::Error) -> CliError {
        match error {
            reshiki_xtb_worker::client::Error::Unsupported(message) => CliError::Failed(message),
            error => failed(error),
        }
    }
    let cancel = Cancel::default();
    let (mut session, hello) =
        Session::start(&executable, limits, &cancel).map_err(calculation_error)?;
    let opened = session.open(&open, &cancel).map_err(calculation_error)?;
    if let Some(warning) = crate::xtb_data::valence_spin_warning(
        open.method.xtb_method(),
        &open.numbers,
        &opened.core_electrons,
        opened.uhf,
    ) {
        let _ = writeln!(err, "reshiki: {warning}");
    }
    if let Some(request) = &command.cube {
        // The worker's resolved spin, which decides the cube names; its
        // valence electron count need not share the total count's parity.
        let bytes = super::cube::preflight(
            &request.dir,
            &request.orbitals,
            request.spacing,
            request.esp,
            &open.positions,
            opened.uhf > 0,
        )
        .map_err(CliError::Failed)?;
        let _ = writeln!(
            err,
            "reshiki: writing cube files in {}, about {:.1} MB",
            request.dir.display(),
            bytes as f64 / 1e6
        );
    }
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
                ..Compute::default()
            },
            &cancel,
        )
        .map_err(calculation_error)?;
    session.close(&cancel).map_err(calculation_error)?;
    let geometry = Geometry {
        numbers: open.numbers,
        positions: open.positions,
    };
    Ok((computed, hello, geometry))
}

#[cfg(feature = "xtb")]
fn failed(error: impl std::fmt::Display) -> super::host::CliError {
    super::host::CliError::Failed(error.to_string())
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
    fn accepts_large_xyz_frames_and_checks_the_header_before_allocating() {
        let count = reshiki_xtb_worker::protocol::MAX_ATOMS;
        let text = format!("{count}\n\n{}", "He 0 0 0\n".repeat(count));
        assert_eq!(xyz(text.as_bytes()).unwrap().numbers.len(), count);
        let oversized = format!("{}\n", count + 1);
        assert!(
            xyz(oversized.as_bytes())
                .err()
                .unwrap()
                .contains(&format!("1 to {count}"))
        );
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
