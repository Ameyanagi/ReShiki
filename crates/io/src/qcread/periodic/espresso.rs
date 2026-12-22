use super::{
    ANGSTROM_PER_BOHR, Atom, Cell, Error, Frames, Vector, atom_count, cartesian, element, number,
    partial_vector, vector,
};
use std::collections::HashMap;

#[derive(Default)]
struct System {
    count: Option<usize>,
    alat: Option<f64>,
    cell: Option<Cell>,
}

impl System {
    fn keep(
        &self,
        frames: &mut Frames,
        atoms: &[Atom],
        mut positions: Vec<Vector>,
        unit: &str,
    ) -> Result<(), Error> {
        let cell = self.cell.ok_or_else(|| {
            Error::Invalid("Missing Quantum ESPRESSO cell for ATOMIC_POSITIONS".into())
        })?;
        if unit == "crystal" {
            for position in &mut positions {
                *position = cartesian(cell, *position);
            }
        } else {
            let factor = scale(unit, self.alat)?;
            for position in positions.iter_mut().flatten() {
                *position *= factor;
            }
        }
        frames.keep(atoms, positions, cell)
    }
}

fn positive(raw: &str) -> Result<f64, Error> {
    number(raw)
        .filter(|n| *n > 0.)
        .ok_or_else(|| Error::Invalid(format!("Invalid lattice parameter {raw}")))
}

fn count(raw: &str) -> Result<usize, Error> {
    atom_count(
        raw.parse()
            .map_err(|_| Error::Invalid("Invalid Quantum ESPRESSO atom count".into()))?,
    )
}

fn species(label: &str) -> Option<Atom> {
    element(label.trim_end_matches(|c: char| c.is_ascii_digit()))
}

fn system(text: &str, frames: &mut Frames) -> Result<System, Error> {
    let mut body = String::new();
    let mut inside = false;
    for row in text.lines() {
        let row = row.split('!').next().unwrap_or_default().trim();
        let row = if !inside {
            let Some((key, rest)) = row.split_at_checked("&system".len()) else {
                continue;
            };
            if !key.eq_ignore_ascii_case("&system") {
                continue;
            }
            inside = true;
            rest
        } else {
            row
        };
        let (row, end) = row
            .split_once('/')
            .or_else(|| {
                row.split_once('&')
                    .filter(|(_, word)| word.eq_ignore_ascii_case("end"))
            })
            .map_or((row, false), |(s, _)| (s, true));
        body.push_str(row);
        body.push(' ');
        if end {
            inside = false;
            break;
        }
    }
    if inside {
        return Err(Error::Invalid("Unterminated &SYSTEM namelist".into()));
    }
    let mut settings = HashMap::new();
    let separator = |c: char| c.is_ascii_whitespace() || c == ',';
    let mut rest = body.as_str();
    while let Some((before, after)) = rest.split_once('=') {
        let name = before
            .trim_end()
            .rsplit(separator)
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let (value, tail) = after
            .trim_start()
            .split_once(separator)
            .unwrap_or((after.trim(), ""));
        if settings.insert(name.clone(), value).is_some() {
            return Err(Error::Invalid(format!("Repeated &SYSTEM setting {name}")));
        }
        rest = tail;
    }
    let required = |key: &str| {
        settings
            .get(key)
            .copied()
            .ok_or_else(|| Error::Invalid(format!("Expected {key} in &SYSTEM")))
    };
    let nat = count(required("nat")?)?;
    if let Some(value) = settings.get("tot_charge") {
        let charge = number(value)
            .filter(|n| f64::from(*n as i32) == *n)
            .ok_or_else(|| Error::Unsupported("The cell charge must be an integer".into()))?;
        frames.charge = Some(charge as i32);
    }
    let bravais: i32 = required("ibrav")?
        .parse()
        .map_err(|_| Error::Invalid("Invalid ibrav".into()))?;
    let bohr = settings.contains_key("celldm(1)");
    if bohr && settings.contains_key("a") {
        return Err(Error::Invalid("Specify either A or celldm(1)".into()));
    }
    let alat = if bohr {
        Some(positive(required("celldm(1)")?)? * ANGSTROM_PER_BOHR)
    } else {
        settings.get("a").map(|v| positive(v)).transpose()?
    };
    if bravais == 0 {
        return Ok(System {
            count: Some(nat),
            alat,
            cell: None,
        });
    }
    let a = alat.ok_or_else(|| Error::Invalid("Missing A or celldm(1) for ibrav".into()))?;
    let b = || {
        if bohr {
            Ok(a * positive(required("celldm(2)")?)?)
        } else {
            positive(required("b")?)
        }
    };
    let c = || {
        if bohr {
            Ok(a * positive(required("celldm(3)")?)?)
        } else {
            positive(required("c")?)
        }
    };
    let h = 0.5 * a;
    let cell = match bravais {
        1 => [[a, 0., 0.], [0., a, 0.], [0., 0., a]],
        2 => [[-h, 0., h], [0., h, h], [-h, h, 0.]],
        3 => [[h, h, h], [-h, h, h], [-h, -h, h]],
        4 => [[a, 0., 0.], [-h, 3f64.sqrt() * h, 0.], [0., 0., c()?]],
        6 => [[a, 0., 0.], [0., a, 0.], [0., 0., c()?]],
        8 => [[a, 0., 0.], [0., b()?, 0.], [0., 0., c()?]],
        _ => {
            return Err(Error::Unsupported(format!(
                "Use ibrav=0 and CELL_PARAMETERS instead of ibrav={bravais}"
            )));
        }
    };
    Ok(System {
        count: Some(nat),
        alat,
        cell: Some(cell),
    })
}

fn units(card: &str) -> String {
    card.split_once(char::is_whitespace)
        .map_or("", |(_, units)| units)
        .trim()
        .trim_matches(['(', ')', '{', '}'])
        .trim()
        .to_ascii_lowercase()
}

fn scale(unit: &str, alat: Option<f64>) -> Result<f64, Error> {
    match unit {
        "bohr" => Ok(ANGSTROM_PER_BOHR),
        "angstrom" => Ok(1.),
        "alat" => {
            alat.ok_or_else(|| Error::Invalid("No lattice parameter for alat coordinates".into()))
        }
        _ => Err(Error::Unsupported(format!(
            "Expected bohr, angstrom or alat units, found '{unit}'"
        ))),
    }
}

pub(super) fn input(text: &str, frames: &mut Frames) -> Result<(), Error> {
    let system = system(text, frames)?;
    coordinates(text, frames, system, false)
}

pub(super) fn output(text: &str, frames: &mut Frames) -> Result<(), Error> {
    coordinates(text, frames, System::default(), true)
}

fn coordinates(
    text: &str,
    frames: &mut Frames,
    mut system: System,
    output: bool,
) -> Result<(), Error> {
    // Input cards may be in either order. In an output every new coordinate
    // block uses the latest preceding lattice, even in a variable-cell run.
    let mut pending = None;
    let mut lines = text
        .lines()
        .enumerate()
        .map(|(i, row)| (i + 1, row.split('!').next().unwrap_or_default().trim()))
        .filter(|(_, row)| !row.is_empty())
        .peekable();
    while let Some((line, row)) = lines.next() {
        let key = row.split_whitespace().next().unwrap_or_default();
        let axes = output && row.starts_with("crystal axes:");
        let sites = output && row.starts_with("site n.") && row.contains("positions");
        if output && row.starts_with("number of atoms/cell") {
            let (_, n) = row
                .split_once('=')
                .ok_or_else(|| Error::at(line, "Missing atom count"))?;
            system.count = Some(count(n.trim())?);
        } else if output && row.starts_with("lattice parameter (alat)") {
            let raw = row
                .split_once('=')
                .and_then(|(_, value)| value.split_whitespace().next())
                .ok_or_else(|| Error::at(line, "Missing alat"))?;
            system.alat = Some(positive(raw)? * ANGSTROM_PER_BOHR);
        } else if axes || key.eq_ignore_ascii_case("CELL_PARAMETERS") {
            if !output && system.cell.is_some() {
                return Err(Error::at(
                    line,
                    "Multiple Quantum ESPRESSO cell definitions",
                ));
            }
            let mut unit = units(row);
            if axes {
                if !row.contains("units of alat") {
                    return Err(Error::at(line, "Expected crystal axes in units of alat"));
                }
                unit = "alat".into();
            } else if let Some(("alat", raw)) =
                unit.split_once('=').map(|(key, v)| (key.trim(), v.trim()))
            {
                system.alat = Some(positive(raw)? * ANGSTROM_PER_BOHR);
                unit = "alat".into();
            }
            let factor = scale(&unit, system.alat)?;
            let mut cell = [[0.; 3]; 3];
            frames.partial = true;
            for axis in &mut cell {
                let Some((line, row)) = lines.next() else {
                    return Ok(());
                };
                let values = if axes {
                    let (_, values) = row
                        .split_once('=')
                        .ok_or_else(|| Error::at(line, "Expected a crystal axis"))?;
                    values.trim().trim_matches(['(', ')'])
                } else {
                    row
                };
                if output && lines.peek().is_none() && partial_vector(values) {
                    return Ok(());
                }
                *axis = vector(values.split_whitespace())
                    .ok_or_else(|| Error::at(line, "Expected three lattice components"))?
                    .map(|v| v * factor);
            }
            system.cell = Some(cell);
        } else if sites || key.eq_ignore_ascii_case("ATOMIC_POSITIONS") {
            if pending.is_some() {
                return Err(Error::at(
                    line,
                    "Multiple ATOMIC_POSITIONS cards in one input",
                ));
            }
            let count = system
                .count
                .ok_or_else(|| Error::at(line, "Missing Quantum ESPRESSO atom count"))?;
            let unit = if sites {
                if row.contains("(alat units)") {
                    "alat".into()
                } else if row.contains("(cryst. coord.)") {
                    "crystal".into()
                } else {
                    return Err(Error::at(line, "Unknown PWSCF site units"));
                }
            } else {
                units(row)
            };
            let mut atoms = Vec::with_capacity(count);
            let mut positions = Vec::with_capacity(count);
            frames.partial = true;
            for _ in 0..count {
                let Some((line, row)) = lines.next() else {
                    return Ok(());
                };
                let mut fields = row.split_whitespace();
                let label = fields.nth(usize::from(sites)).unwrap_or_default();
                let atom = species(label).ok_or_else(|| {
                    Error::at(line, format!("Unknown Quantum ESPRESSO species '{label}'"))
                })?;
                let xyz = if sites {
                    let values = row
                        .split_once('=')
                        .map_or("", |(_, s)| s.trim().trim_matches(['(', ')']));
                    vector(values.split_whitespace())
                } else {
                    vector(fields)
                };
                let Some(xyz) = xyz else {
                    if output && lines.peek().is_none() && row.split_whitespace().count() < 4 {
                        return Ok(());
                    }
                    return Err(Error::at(line, "Expected three position components"));
                };
                atoms.push(atom);
                positions.push(xyz);
            }
            if lines.peek().is_some_and(|(_, row)| {
                let mut fields = row.split_whitespace();
                fields.next().and_then(species).is_some() && vector(fields).is_some()
            }) {
                return Err(Error::at(
                    line,
                    "More positions than the Quantum ESPRESSO atom count",
                ));
            }
            if output {
                system.keep(frames, &atoms, positions, &unit)?;
            } else {
                pending = Some((atoms, positions, unit));
            }
        }
    }
    if let Some((atoms, positions, unit)) = pending {
        system.keep(frames, &atoms, positions, &unit)?;
    }
    Ok(())
}
