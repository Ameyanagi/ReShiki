use super::{ANGSTROM_PER_BOHR, Error, Frames, atom_count, cartesian, element, vector};
use std::collections::HashMap;

fn scale(unit: &str) -> Result<f64, Error> {
    match unit.trim_matches(['[', ']']).to_ascii_lowercase().as_str() {
        "angstrom" => Ok(1.),
        "bohr" | "au" => Ok(ANGSTROM_PER_BOHR),
        _ => Err(Error::Unsupported(format!(
            "Unsupported CP2K length unit {unit}"
        ))),
    }
}

pub(super) fn read(text: &str, frames: &mut Frames) -> Result<(), Error> {
    let mut sections: Vec<String> = Vec::new();
    let mut kinds = HashMap::new();
    let mut kind = None;
    let mut seen = std::collections::HashSet::new();
    let mut axes = [None; 3];
    let mut lengths = None;
    let mut angles = None;
    let mut scaled = false;
    let mut unit = None;
    let mut rows = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let line = i + 1;
        let row = raw.split(['!', '#']).next().unwrap_or_default().trim();
        if row.starts_with('@') || row.contains('$') {
            return Err(Error::Unsupported(
                "Supply expanded CP2K input without includes or variables".into(),
            ));
        }
        let mut fields = row.split_whitespace();
        let Some(first) = fields.next() else { continue };
        let key = first.to_ascii_uppercase();
        if let Some(name) = key.strip_prefix('&') {
            if name == "END" {
                let closed = sections
                    .pop()
                    .ok_or_else(|| Error::at(line, "Unexpected CP2K &END"))?;
                if fields
                    .next()
                    .is_some_and(|end| !closed.eq_ignore_ascii_case(end))
                {
                    return Err(Error::at(line, "Mismatched CP2K &END"));
                }
                if closed == "KIND" {
                    kind = None;
                }
            } else {
                // &PRINT can also contain &CELL. Only count structure definitions.
                if (matches!(name, "FORCE_EVAL" | "SUBSYS" | "DFT")
                    || (matches!(name, "COORD" | "CELL")
                        && sections.last().is_some_and(|s| s == "SUBSYS")))
                    && !seen.insert(name.to_owned())
                {
                    return Err(Error::Unsupported(format!(
                        "Multiple CP2K &{name} sections are ambiguous"
                    )));
                }
                if name == "KIND" && sections.last().is_some_and(|s| s == "SUBSYS") {
                    let label = fields
                        .next()
                        .ok_or_else(|| Error::at(line, "Missing CP2K kind name"))?
                        .to_ascii_uppercase();
                    if kinds.insert(label.clone(), None).is_some() {
                        return Err(Error::at(line, "Repeated CP2K kind definition"));
                    }
                    kind = Some(label);
                }
                sections.push(name.to_owned());
            }
            continue;
        }
        let section = sections.last().map(String::as_str);
        let parent = sections.iter().rev().nth(1).map(String::as_str);
        let missing = || Error::at(line, format!("Invalid CP2K {key}"));
        match (parent, section, key.as_str()) {
            (_, Some("DFT"), "CHARGE") => {
                frames.charge = Some(
                    fields
                        .next()
                        .and_then(|s| s.parse().ok())
                        .ok_or_else(missing)?,
                );
            }
            (_, Some("DFT"), "MULTIPLICITY") => {
                frames.mult = Some(
                    fields
                        .next()
                        .and_then(|s| s.parse().ok())
                        .ok_or_else(missing)?,
                );
            }
            (Some("SUBSYS"), Some("KIND"), "ELEMENT") => {
                let atom = fields.next().and_then(element).ok_or_else(missing)?;
                let slot = kind
                    .as_ref()
                    .and_then(|k| kinds.get_mut(k))
                    .ok_or_else(missing)?;
                if slot.replace(atom).is_some() {
                    return Err(Error::at(line, "Repeated CP2K kind definition"));
                }
            }
            (Some("SUBSYS"), Some("KIND"), "GHOST")
            | (Some("SUBSYS"), Some("TOPOLOGY"), "COORD_FILE_NAME" | "MULTIPLE_UNIT_CELL") => {
                return Err(Error::Unsupported(format!("CP2K {key} is not supported")));
            }
            (Some("SUBSYS"), Some("CELL"), "PERIODIC")
                if fields.next().is_some_and(|v| v.eq_ignore_ascii_case("XYZ")) => {}
            (Some("SUBSYS"), Some("CELL"), "A" | "B" | "C" | "ABC" | "ALPHA_BETA_GAMMA") => {
                let mut fields = fields.peekable();
                let units = fields.next_if(|s| s.starts_with('['));
                let mut values = vector(&mut fields).ok_or_else(missing)?;
                if fields.next().is_some() {
                    return Err(missing());
                }
                if key == "ALPHA_BETA_GAMMA" {
                    if units.is_some_and(|u| !u.eq_ignore_ascii_case("[deg]"))
                        || angles.replace(values).is_some()
                    {
                        return Err(missing());
                    }
                } else {
                    let factor = scale(units.unwrap_or("angstrom"))?;
                    values = values.map(|v| v * factor);
                    let [a, b, c] = &mut axes;
                    let slot = match key.as_str() {
                        "A" => a,
                        "B" => b,
                        "C" => c,
                        _ => &mut lengths,
                    };
                    if slot.replace(values).is_some() {
                        return Err(missing());
                    }
                }
            }
            (Some("SUBSYS"), Some("CELL"), _) => {
                return Err(Error::Unsupported(format!(
                    "Unsupported CP2K cell option {row}"
                )));
            }
            (Some("SUBSYS"), Some("COORD"), "UNIT") => {
                unit = Some(scale(fields.next().ok_or_else(missing)?)?);
            }
            (Some("SUBSYS"), Some("COORD"), "SCALED") => {
                scaled = match fields
                    .next()
                    .unwrap_or("TRUE")
                    .trim_matches('.')
                    .to_ascii_uppercase()
                    .as_str()
                {
                    "TRUE" | "T" | "YES" | "1" => true,
                    "FALSE" | "F" | "NO" | "0" => false,
                    _ => return Err(missing()),
                };
            }
            (Some("SUBSYS"), Some("COORD"), _) => {
                atom_count(rows.len() + 1)?;
                rows.push((line, first, vector(&mut fields).ok_or_else(missing)?));
            }
            _ => {}
        }
    }
    if let Some(open) = sections.last() {
        return Err(Error::Invalid(format!("Missing CP2K &END {open}")));
    }
    let cell = match (axes, lengths, angles) {
        ([Some(a), Some(b), Some(c)], None, None) => [a, b, c],
        ([None, None, None], Some(abc), angles) => {
            crate::crystal::cell_from_parameters(abc, angles.unwrap_or([90.; 3]))
                .map_err(|e| Error::Invalid(e.to_string()))?
        }
        _ => {
            return Err(Error::Invalid(
                "Supply CP2K CELL with either ABC or three vectors A, B and C".into(),
            ));
        }
    };
    if scaled && unit.is_some() {
        return Err(Error::Invalid(
            "CP2K scaled coordinates cannot specify length units".into(),
        ));
    }
    let mut atoms = Vec::new();
    let mut positions = Vec::new();
    for (line, label, xyz) in rows {
        atoms.push(
            kinds
                .get(&label.to_ascii_uppercase())
                .copied()
                .flatten()
                .or_else(|| element(label))
                .ok_or_else(|| Error::at(line, format!("CP2K kind {label} needs an ELEMENT")))?,
        );
        positions.push(if scaled {
            cartesian(cell, xyz)
        } else {
            xyz.map(|v| v * unit.unwrap_or(1.))
        });
    }
    if frames.mult == Some(0) {
        frames.mult = Some(super::lowest_multiplicity(
            &atoms,
            frames.charge.unwrap_or(0),
        ));
    }
    frames.keep(&atoms, positions, cell)
}
