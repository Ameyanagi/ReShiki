//! Plain XYZ (a molecule without a cell) and extended XYZ, whose comment
//! line gives the cell as `Lattice="ax ay az bx by bz cx cy cz"` and the
//! columns as `Properties=species:S:1:pos:R:3:…`. The crystal import shows
//! the first frame. The quantum chemistry reader uses the same tokenizer.
use super::build::Lattice;
use super::{Atom, Error, Structure, V3, elements, number};
use reshiki_qcdata::{MAX_FRAME_ATOMS, MAX_FRAMES, MAX_TRAJECTORY_ATOMS};

/// The `key=value` pairs of an extended XYZ comment line; keys and values
/// may be quoted with double quotes.
pub(crate) fn pairs(comment: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    let mut rest = comment.trim();
    while !rest.is_empty() {
        let Some((key, after)) = rest.split_once('=') else {
            break;
        };
        let key = key
            .split_whitespace()
            .last()
            .unwrap_or_default()
            .trim_matches('"')
            .to_ascii_lowercase();
        let after = after.trim_start();
        let (value, tail) = if let Some(quoted) = after.strip_prefix('"') {
            // Keep malformed cell values invalid without changing free-form metadata.
            match quoted.split_once('"') {
                Some(pair) => pair,
                None if matches!(key.as_str(), "pbc" | "lattice") => (after, ""),
                None => (quoted, ""),
            }
        } else {
            after.split_once(char::is_whitespace).unwrap_or((after, ""))
        };
        out.push((key, value.to_owned()));
        rest = tail.trim_start();
    }
    out
}

/// Atom columns from `Properties`. Velocity and force are distinct vectors.
struct Columns {
    species: usize,
    atomic_numbers: bool,
    position: usize,
    force: Option<usize>,
}

fn columns(properties: &str) -> Option<Columns> {
    let mut force = None;
    let fields: Vec<&str> = properties.split(':').collect();
    let (mut column, mut species, mut atomic_number, mut position) = (0usize, None, None, None);
    for chunk in fields.chunks(3) {
        let [name, kind, count] = chunk else {
            return None;
        };
        let count: usize = count.parse().ok().filter(|c| (1..=1_000).contains(c))?;
        match (name.to_ascii_lowercase().as_str(), *kind) {
            ("species", "S") if count == 1 => species = Some(column),
            ("z", "I") if count == 1 => atomic_number = Some(column),
            ("pos", "R") if count == 3 => position = Some(column),
            ("forces" | "force", "R") if count == 3 => force = Some(column),
            _ => {}
        }
        column = column.checked_add(count)?;
    }
    // Preserve the established species column when both representations are
    // present. Z is a fallback and must contain integer atomic numbers.
    let (element, atomic_numbers) = species
        .map(|column| (column, false))
        .or_else(|| atomic_number.map(|column| (column, true)))?;
    Some(Columns {
        species: element,
        atomic_numbers,
        position: position?,
        force,
    })
}

impl crate::qc_input::XyzColumns {
    /// Read extended XYZ columns, using ordinary XYZ columns when absent.
    pub fn from_comment(comment: &str) -> Option<Self> {
        let (species, position) = match pairs(comment)
            .into_iter()
            .find(|(key, _)| key == "properties")
        {
            // Export reads element symbols, so a Z-only column is not accepted.
            Some((_, properties)) => {
                let fields = columns(&properties)?;
                if fields.atomic_numbers {
                    return None;
                }
                (fields.species, fields.position)
            }
            None => (0, 1),
        };
        Some(Self { species, position })
    }
}

/// Numbered XYZ lines, shared by the crystal and quantum chemistry readers.
pub(crate) type Lines<'a> = std::iter::Enumerate<std::str::Lines<'a>>;

/// The count and comment lines of one XYZ frame.
pub(crate) struct Header<'a> {
    /// One-based line of the atom count.
    pub line: usize,
    /// Number of atom rows after the comment.
    pub count: usize,
    /// Original comment text.
    pub comment: &'a str,
}

/// The atom rows and extended XYZ metadata of one frame.
pub(crate) struct Frame<A> {
    /// Resolved elements and positions in file order.
    pub atoms: Vec<(A, V3)>,
    force_column: Option<usize>,
    /// Extended XYZ properties with lowercase keys.
    pub pairs: Vec<(String, String)>,
}

/// Read the next frame header, skipping blank lines between frames.
pub(crate) fn header<'a>(lines: &mut Lines<'a>) -> Result<Option<Header<'a>>, Error> {
    let Some((index, count)) = lines.find(|(_, l)| !l.trim().is_empty()) else {
        return Ok(None);
    };
    let line = index + 1;
    let count = count
        .trim()
        .parse()
        .map_err(|_| Error::at(line, "The first line must be the number of atoms"))?;
    let comment = lines.next().map_or("", |(_, comment)| comment);
    Ok(Some(Header {
        line,
        count,
        comment,
    }))
}

/// Advance over discarded atom rows without allocating or parsing their coordinates.
pub(crate) fn skip_atoms(lines: &mut Lines<'_>, count: usize) -> bool {
    count == 0 || lines.nth(count - 1).is_some()
}

/// A malformed atom or comment line, or the one-based line of a missing atom.
pub(crate) enum FrameError {
    /// The comment or atom row breaks the format.
    Invalid(Error),
    /// The file ended before this one-based atom line.
    Incomplete(usize),
}

/// Parse one frame in file order. The caller resolves element names and can
/// validate comment metadata before the atom rows are read.
pub(crate) fn read_frame<A>(
    header: &Header<'_>,
    lines: &mut Lines<'_>,
    element: impl Fn(&str) -> Option<A>,
    check_comment: impl FnOnce(&[(String, String)]) -> Result<(), Error>,
) -> Result<Frame<A>, FrameError> {
    let pairs = pairs(header.comment);
    check_comment(&pairs).map_err(FrameError::Invalid)?;
    let Columns {
        species,
        atomic_numbers,
        position,
        force,
    } = match value(&pairs, "properties") {
        Some(p) => columns(p).ok_or_else(|| {
            FrameError::Invalid(Error::at(
                header.line + 1,
                "Properties needs species:S:1 or Z:I:1, and pos:R:3 columns",
            ))
        })?,
        None => Columns {
            species: 0,
            atomic_numbers: false,
            position: 1,
            force: None,
        },
    };
    let mut atoms = Vec::with_capacity(header.count);
    for i in 0..header.count {
        let (index, text) = lines
            .next()
            .ok_or(FrameError::Incomplete(header.line + 2 + i))?;
        let line = index + 1;
        let missing =
            || FrameError::Invalid(Error::at(line, "An atom line needs an element and x, y, z"));
        let words: Vec<&str> = text.split_whitespace().collect();
        let name = words.get(species).ok_or_else(missing)?;
        let invalid_element =
            || FrameError::Invalid(Error::at(line, &format!("'{name}' is not an element")));
        let digits = name.strip_prefix('+').unwrap_or(name);
        if atomic_numbers && (digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit())) {
            return Err(FrameError::Invalid(Error::at(
                line,
                "Expected an atomic number in the Z column",
            )));
        }
        let element = element(name).ok_or_else(invalid_element)?;
        let mut xyz = [0.; 3];
        for (k, v) in xyz.iter_mut().enumerate() {
            *v = words
                .get(position + k)
                .and_then(|w| number(w))
                .ok_or_else(missing)?;
        }
        atoms.push((element, xyz));
    }
    Ok(Frame {
        atoms,
        pairs,
        force_column: force,
    })
}

/// Look up an extended XYZ comment property by its lowercase key.
pub(crate) fn value<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

/// Consecutive XYZ geometries with the same nuclei in the same order.
pub struct XyzTrajectory {
    /// Atomic numbers and mass numbers (zero means natural abundance).
    pub nuclei: Vec<(u8, u16)>,
    pub frames: Vec<XyzStep>,
}

pub struct XyzStep {
    pub positions: Vec<[f64; 3]>,
    pub lattice: Option<[[f64; 3]; 3]>,
    pub energy: Option<f64>,
    pub step: Option<usize>,
    pub time_fs: Option<f64>,
    pub temperature_k: Option<f64>,
    pub target_temperature_k: Option<f64>,
    pub forces: Vec<[f64; 3]>,
}

/// Leave single structures that fit the drawing importer to that importer.
/// Studio can load larger XYZ structures directly as one coordinate frame.
pub fn read_xyz_trajectory(text: &str) -> Result<Option<XyzTrajectory>, Error> {
    let mut lines = text.lines().enumerate();
    let Some(first) = header(&mut lines)? else {
        return Ok(None);
    };
    let mut rest = lines.clone();
    if first.count <= super::MAX_ATOMS
        && (!skip_atoms(&mut rest, first.count) || !rest.any(|(_, row)| !row.trim().is_empty()))
    {
        return Ok(None);
    }

    read_steps(first, lines, false).map(Some)
}

/// Read the first geometry of a calculation input, including extended XYZ
/// properties and periodicity. Subsequent frames are not calculation inputs.
pub fn read_xyz_frame(text: &str) -> Result<XyzTrajectory, Error> {
    let mut lines = text.lines().enumerate();
    let first = header(&mut lines)?.ok_or_else(|| Error::new("Missing XYZ atom count"))?;
    read_steps(first, lines, true)
}

fn read_steps(
    first: Header<'_>,
    mut lines: Lines<'_>,
    first_only: bool,
) -> Result<XyzTrajectory, Error> {
    let mut next = Some(first);
    let mut nuclei = Vec::new();
    let mut frames: Vec<XyzStep> = Vec::new();
    while let Some(h) = next {
        let step = frames.len() + 1;
        let invalid = |reason: &str| Error::new(&format!("Trajectory frame {step}: {reason}"));
        if step > MAX_FRAMES {
            return Err(invalid(&format!(
                "at most {MAX_FRAMES} frames are supported"
            )));
        }
        if !(1..=MAX_FRAME_ATOMS).contains(&h.count) {
            return Err(invalid(&format!("expected 1 to {MAX_FRAME_ATOMS} atoms")));
        }
        if frames.len() * nuclei.len() + h.count > MAX_TRAJECTORY_ATOMS {
            return Err(invalid(&format!(
                "at most {MAX_TRAJECTORY_ATOMS} atom rows are supported across all frames"
            )));
        }
        let rows = lines.clone();
        let mut lattice = None;
        let frame = read_frame(&h, &mut lines, crate::qcread::xyz_species, |pairs| {
            lattice = read_lattice(h.line + 1, pairs)?.map(|cell| cell.vectors);
            Ok(())
        })
        .map_err(|err| match err {
            FrameError::Invalid(err) => invalid(&err.to_string()),
            FrameError::Incomplete(_) => invalid("missing atom rows"),
        })?;
        let (species, positions): (Vec<_>, Vec<_>) = frame.atoms.into_iter().unzip();
        if let Some(start) = frames.first() {
            if species != nuclei {
                return Err(invalid("atom count, element or isotope changed"));
            }
            if lattice.is_some() != start.lattice.is_some() {
                return Err(invalid("periodicity changed"));
            }
        } else {
            nuclei = species;
        }
        let mut forces = Vec::new();
        if let Some(column) = frame.force_column {
            for (index, row) in rows.take(h.count) {
                let mut values = row.split_whitespace().skip(column);
                let mut force = [0.; 3];
                for component in &mut force {
                    *component = values
                        .next()
                        .and_then(number)
                        .ok_or_else(|| invalid(&format!("invalid force on line {}", index + 1)))?;
                }
                forces.push(force);
            }
        }
        let scalar = |name: &str| {
            value(&frame.pairs, name)
                .map(|s| number(s).ok_or_else(|| invalid(&format!("invalid {name}"))))
                .transpose()
        };
        frames.push(XyzStep {
            positions,
            lattice,
            energy: scalar("energy")?,
            step: value(&frame.pairs, "step").and_then(|s| s.parse().ok()),
            time_fs: scalar("time_fs")?,
            temperature_k: scalar("temperature_k")?,
            target_temperature_k: scalar("target_temperature_k")?,
            forces,
        });
        if first_only {
            break;
        }
        next = header(&mut lines)
            .map_err(|err| Error::new(&format!("Trajectory frame {}: {err}", step + 1)))?;
    }
    Ok(XyzTrajectory { nuclei, frames })
}

pub(super) fn read(text: &str) -> Result<Structure, Error> {
    let mut lines = text.lines().enumerate();
    let first = header(&mut lines)?.ok_or_else(|| Error::new("The XYZ file is empty"))?;
    let count = first.count;
    if count > super::MAX_ATOMS {
        return Err(Error(format!(
            "The structure has {count} atoms; at most {} can be shown",
            super::MAX_ATOMS
        )));
    }
    let mut lattice = None;
    let frame = read_frame(
        &first,
        &mut lines,
        |name| {
            let (z, isotope) = crate::qcread::xyz_species(name)?;
            Some((elements::from_number(z.into())?, isotope))
        },
        |pairs| {
            lattice = read_lattice(first.line + 1, pairs)?;
            Ok(())
        },
    )
    .map_err(|error| match error {
        FrameError::Invalid(error) => error,
        FrameError::Incomplete(_) => Error(format!("The XYZ file ends before its {count} atoms")),
    })?;

    let atoms = frame
        .atoms
        .into_iter()
        .map(|((element, isotope), xyz)| Atom {
            element,
            isotope,
            charge: 0,
            label: String::new(),
            xyz,
            adp: None,
            asymmetric: false,
        })
        .collect();
    let mut frames = 1;
    while frames <= MAX_FRAMES
        && let Ok(Some(next)) = header(&mut lines)
        && skip_atoms(&mut lines, next.count)
    {
        frames += 1;
    }
    let mut warnings = Vec::new();
    if frames > 1 {
        let frames = if frames > MAX_FRAMES {
            format!("at least {frames}")
        } else {
            frames.to_string()
        };
        warnings.push(format!(
            "This XYZ file has {frames} frames; the first is shown"
        ));
    }
    Ok(Structure {
        lattice,
        atoms,
        warnings,
    })
}

fn read_lattice(line: usize, pairs: &[(String, String)]) -> Result<Option<Lattice>, Error> {
    // Partly periodic structures, such as slabs, are not supported; a
    // structure periodic along no axis is a molecule.
    let lattice = value(pairs, "lattice");
    let periodic = if let Some(pbc) = value(pairs, "pbc") {
        let flags: Option<Vec<_>> = pbc
            .split_whitespace()
            .map(|flag| match flag {
                "T" | "t" | "True" | "true" | "TRUE" | "1" => Some(true),
                "F" | "f" | "False" | "false" | "FALSE" | "0" => Some(false),
                _ => None,
            })
            .collect();
        match flags.as_deref() {
            Some([true, true, true]) => true,
            Some([false, false, false]) => false,
            _ => {
                return Err(Error::at(
                    line,
                    "Only pbc=\"T T T\" or \"F F F\" is supported",
                ));
            }
        }
    } else {
        lattice.is_some()
    };
    let Some(text) = lattice else {
        return if periodic {
            Err(Error::at(line, "Periodic XYZ needs a Lattice"))
        } else {
            Ok(None)
        };
    };
    let mut values = text.split_whitespace();
    let mut vectors = [[0.; 3]; 3];
    for component in vectors.iter_mut().flatten() {
        *component = values
            .next()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|x| x.is_finite())
            .ok_or_else(|| Error::at(line, "Lattice needs nine numbers"))?;
    }
    if values.next().is_some() {
        return Err(Error::at(line, "Lattice needs nine numbers"));
    }
    if !periodic {
        return Ok(None);
    }
    Lattice::new(vectors)
        .map(Some)
        .map_err(|e| Error::at(line, &e.to_string()))
}
