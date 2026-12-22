//! Q-Chem molecular inputs and complete Standard Nuclear Orientation tables.
use super::{
    Error, Format, MAX_JOBS, QcFile, Step, frame, input, lowest_multiplicity, xyz_species,
};
use reshiki_qcdata::{ANGSTROM_PER_BOHR, MAX_FRAME_ATOMS};

#[cfg(test)]
mod tests;

const ORIENTATION: &str = "Standard Nuclear Orientation";

fn clean(line: &str) -> &str {
    line.split(['!', '#']).next().unwrap_or_default().trim()
}

fn orientation(line: &str) -> Option<&str> {
    let (name, units) = line.split_at_checked(ORIENTATION.len())?;
    (name.eq_ignore_ascii_case(ORIENTATION)
        && (units.trim().is_empty() || units.trim().starts_with('(')))
    .then(|| units.trim())
}

pub(super) fn detect(head: &str) -> Option<Format> {
    let mut molecule = false;
    let mut comment = false;
    for line in head.lines().map(clean) {
        if comment {
            comment = !line.eq_ignore_ascii_case("$end");
        } else if line.eq_ignore_ascii_case("$comment") {
            comment = true;
        } else if orientation(line).is_some() || line.eq_ignore_ascii_case("Welcome to Q-Chem") {
            // Outputs echo the entire input before printing any coordinates.
            return Some(Format::QchemOutput);
        } else if line.eq_ignore_ascii_case("$molecule") {
            molecule = true;
        }
    }
    molecule.then_some(Format::QchemInput)
}

pub(super) fn read(format: Format, text: &str) -> Result<QcFile, Error> {
    let mut file = QcFile {
        format,
        program: None,
        program_version: None,
        jobs: Vec::new(),
        warnings: Vec::new(),
    };
    if format == Format::QchemInput {
        molecule(text, &mut file)?;
    } else {
        file.program = Some("Q-Chem".into());
        output(text, &mut file)?;
    }
    Ok(file)
}

fn state(line: usize, row: &str) -> Result<(i32, u32), Error> {
    if let Some((charge, mult)) = row.split_once(',') {
        return input::spin(charge.trim(), mult.trim(), line);
    }
    let mut fields = row.split_whitespace();
    match (fields.next(), fields.next(), fields.next()) {
        (Some(charge), Some(mult), None) => input::spin(charge, mult, line),
        _ => Err(Error::at(line, "Expected Q-Chem charge and multiplicity")),
    }
}

fn molecule(text: &str, file: &mut QcFile) -> Result<(), Error> {
    let mut atoms = Vec::new();
    let mut variables = Vec::new();
    let mut internal = false;
    let mut after_atoms = false;
    let mut scale = 1.;
    let mut spin = None;
    let mut title = "";
    let mut section = "";
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let row = clean(raw);
        if row.is_empty() {
            if internal && raw.trim().is_empty() && !atoms.is_empty() {
                after_atoms = true;
            }
            continue;
        }
        if row == "@@@" {
            file.warnings
                .push("Read the geometry of the first Q-Chem job".into());
            break;
        }
        if row.eq_ignore_ascii_case("$end") {
            if section.eq_ignore_ascii_case("$molecule") && atoms.is_empty() {
                return Err(Error::at(
                    line,
                    "The Q-Chem $molecule section has no coordinates",
                ));
            }
            section = "";
        } else if section.eq_ignore_ascii_case("$comment") {
            if title.is_empty() {
                title = raw.trim();
            }
        } else if row.starts_with('$') {
            if !section.is_empty() {
                return Err(Error::at(line, format!("Missing $end after {section}")));
            }
            if row.eq_ignore_ascii_case("$molecule") && spin.is_some() {
                return Err(Error::at(
                    line,
                    "Found more than one $molecule section in a Q-Chem job",
                ));
            }
            section = row;
        } else if section.eq_ignore_ascii_case("$molecule") {
            if row.eq_ignore_ascii_case("read") {
                return Err(Error::Unsupported(
                    "Q-Chem reads this geometry from a previous job. Open its output instead."
                        .into(),
                ));
            }
            if row == "--" {
                return Err(Error::Unsupported(
                    "Q-Chem fragment inputs are not supported".into(),
                ));
            }
            if spin.is_none() {
                spin = Some(state(line, row)?);
            } else if after_atoms {
                variables.push((line, row));
            } else {
                if row.starts_with('@') {
                    return Err(Error::Unsupported(format!(
                        "Line {line}: Q-Chem ghost atoms are not supported"
                    )));
                }
                if atoms.is_empty() {
                    internal = row.split_whitespace().count() == 1;
                }
                if atoms.len() == MAX_FRAME_ATOMS {
                    return Err(Error::Unsupported(format!(
                        "Q-Chem geometries are limited to {MAX_FRAME_ATOMS} atoms"
                    )));
                }
                atoms.push((line, row));
            }
        } else if section.eq_ignore_ascii_case("$rem") {
            let mut fields = row
                .split(|c: char| c.is_whitespace() || c == '=')
                .filter(|s| !s.is_empty());
            if fields
                .next()
                .is_some_and(|key| key.eq_ignore_ascii_case("input_bohr"))
            {
                scale = match fields
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "true" | "1" => ANGSTROM_PER_BOHR,
                    "false" | "0" => 1.,
                    _ => return Err(Error::at(line, "Expected TRUE or FALSE for INPUT_BOHR")),
                };
            }
        }
    }
    if !section.is_empty() {
        return Err(Error::Invalid(format!("Missing $end after {section}")));
    }
    let (charge, mult) =
        spin.ok_or_else(|| Error::Invalid("No Q-Chem $molecule section".into()))?;
    let kind = if internal {
        input::CoordinateKind::ZMatrix
    } else {
        input::CoordinateKind::Cartesian
    };
    let values = input::gaussian_variables(variables.iter());
    if values.len() != variables.len() {
        return Err(Error::Invalid(
            "Expected Q-Chem Z-matrix variables after the blank line".into(),
        ));
    }
    let frame = input::coordinates(&atoms, kind, &values, scale, charge, mult)?;
    file.jobs.push(input::geometry_job(frame, title));
    Ok(())
}

fn output(text: &str, file: &mut QcFile) -> Result<(), Error> {
    let mut lines = text
        .lines()
        .enumerate()
        .map(|(i, row)| (i + 1, clean(row)))
        .filter(|(_, row)| !row.is_empty());
    let (mut charge, mut multiplicity) = (None, None);
    let mut assumed = false;
    let mut new_job = true;
    while let Some((line, row)) = lines.next() {
        if row.eq_ignore_ascii_case("$comment") {
            lines
                .by_ref()
                .find(|(_, row)| row.eq_ignore_ascii_case("$end"));
            continue;
        }
        if row.eq_ignore_ascii_case("$molecule") {
            // The echo provides the state, never the geometry or its units.
            new_job = true;
            let Some((i, row)) = lines.next() else { break };
            // A chained job's READ carries the preceding molecule's state.
            // Its own orientation table still supplies the new coordinates.
            if !row.eq_ignore_ascii_case("read") {
                let (c, m) = state(i, row)?;
                (charge, multiplicity) = (Some(c), Some(m));
            }
            continue;
        }
        let Some(units) = orientation(row) else {
            if let Some((key, value)) = row.split_once('=') {
                match key.trim() {
                    "Charge" | "Molecular Charge" | "Total Charge" => {
                        if let Some((c, m)) = value.split_once("Multiplicity") {
                            let (c, m) = input::spin(
                                c.trim().strip_suffix(',').unwrap_or(c).trim(),
                                m.trim_start_matches([' ', '=']).trim(),
                                line,
                            )?;
                            (charge, multiplicity) = (Some(c), Some(m));
                        } else if key.trim() == "Total Charge"
                            && value.split_whitespace().next().is_some_and(|v| {
                                v.contains('.') && v.parse::<f64>().is_ok_and(f64::is_finite)
                            })
                        {
                            // Population analysis reports a decimal sum, not a new state.
                            continue;
                        } else {
                            charge = Some(
                                value
                                    .trim()
                                    .parse()
                                    .map_err(|_| Error::at(line, "Invalid Q-Chem charge"))?,
                            );
                        }
                    }
                    "Multiplicity" | "Spin Multiplicity" => {
                        multiplicity = Some(
                            value
                                .trim()
                                .parse()
                                .map_err(|_| Error::at(line, "Invalid Q-Chem multiplicity"))?,
                        );
                    }
                    _ => (),
                }
            }
            continue;
        };
        let scale = match units.to_ascii_lowercase().as_str() {
            "(angstroms)" | "(angstrom)" | "(Å)" | "(å)" => 1.,
            "(bohr)" | "(bohrs)" | "(a.u.)" | "(atomic units)" => ANGSTROM_PER_BOHR,
            _ => {
                return Err(Error::Unsupported(format!(
                    "Line {line}: unknown Q-Chem orientation units {units}"
                )));
            }
        };
        // Wait for the closing rule before parsing the rows. A cut-off
        // optimization may end in the middle of an atom or its coordinates.
        let mut rows = Vec::new();
        let mut closed = false;
        for (i, row) in lines.by_ref() {
            if row.len() >= 3 && row.bytes().all(|c| c == b'-') {
                if rows.is_empty() {
                    continue;
                }
                closed = true;
                break;
            }
            if rows.is_empty()
                && row
                    .split_whitespace()
                    .map(str::to_ascii_lowercase)
                    .eq(["i", "atom", "x", "y", "z"])
            {
                continue;
            }
            if rows.len() == MAX_FRAME_ATOMS {
                return Err(Error::Unsupported(format!(
                    "Q-Chem geometries are limited to {MAX_FRAME_ATOMS} atoms"
                )));
            }
            rows.push((i, row));
        }
        if !closed {
            if file.jobs.is_empty() {
                return Err(Error::at(
                    line,
                    "Incomplete Q-Chem Standard Nuclear Orientation table",
                ));
            }
            file.warnings.push(format!(
                "Skipped the incomplete Q-Chem orientation starting at line {line}"
            ));
            break;
        }
        let mut atoms = Vec::new();
        let mut positions = Vec::new();
        for (i, row) in rows {
            let mut fields = row.split_whitespace();
            if fields.next().and_then(|n| n.parse::<usize>().ok()) != Some(atoms.len() + 1) {
                return Err(Error::at(
                    i,
                    "Expected consecutive Q-Chem atom numbers starting at 1",
                ));
            }
            let Some(atom) = fields.next().and_then(xyz_species) else {
                return Err(Error::at(i, "Expected a Q-Chem atom symbol or number"));
            };
            let (Some(x), Some(y), Some(z), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                return Err(Error::at(i, "Expected three Q-Chem Cartesian coordinates"));
            };
            positions.push(input::cartesian([x, y, z], i)?.map(|v| v * scale));
            atoms.push(atom);
        }
        assumed |= charge.is_none() || multiplicity.is_none();
        let charge = charge.unwrap_or(0);
        let mult = multiplicity.unwrap_or_else(|| lowest_multiplicity(&atoms, charge));
        let frame = frame(&atoms, positions, charge, mult)?;
        if new_job {
            if file.jobs.len() == MAX_JOBS {
                return Err(Error::Unsupported(format!(
                    "The file holds more than {MAX_JOBS} Q-Chem jobs"
                )));
            }
            let mut job = input::geometry_job(frame, "");
            job.index = file.jobs.len() as u32;
            file.jobs.push(job);
            new_job = false;
        } else if let Some(job) = file.jobs.last_mut() {
            if job
                .steps
                .first()
                .is_some_and(|first| first.frame.numbers != frame.numbers)
            {
                return Err(Error::at(line, "Atom list changed within a Q-Chem job"));
            }
            job.steps.push(Step {
                frame,
                cell: None,
                energy_hartree: None,
                label: None,
            });
        }
    }
    if file.jobs.is_empty() {
        return Err(Error::Invalid(
            "No complete Q-Chem Standard Nuclear Orientation table".into(),
        ));
    }
    let count: usize = file.jobs.iter().map(|job| job.steps.len()).sum();
    if count > 1 {
        file.warnings
            .push(format!("Read the last of {count} complete geometries"));
    }
    if assumed {
        file.warnings.push(
            "For missing Q-Chem state fields, assumed neutral charge or the lowest spin state."
                .into(),
        );
    }
    Ok(())
}
