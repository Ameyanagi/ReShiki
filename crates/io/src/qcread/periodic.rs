//! Periodic calculation geometries. Keep only the last complete geometry and
//! the cell that was current when its positions were printed.
use super::{Error, Format, Job, JobKind, QcFile, Step, element, frame, lowest_multiplicity};
use reshiki_qcdata::{ANGSTROM_PER_BOHR, MAX_FRAME_ATOMS};

mod cp2k;
mod espresso;
mod vasp;

#[cfg(test)]
mod tests;

type Atom = (u8, u16);
type Vector = [f64; 3];
type Cell = [Vector; 3];

pub(super) fn detect(head: &str) -> Option<Format> {
    if head.contains("<modeling>") && (head.contains("<atominfo>") || head.contains(">vasp<")) {
        return Some(Format::VaspXml);
    }
    let mut system = false;
    let mut positions = false;
    let mut subsys = false;
    let mut cp2k = false;
    let mut counts = false;
    let mut lattice = false;
    for row in head.lines().map(str::trim) {
        if row.starts_with("Program PWSCF") {
            return Some(Format::EspressoOutput);
        }
        if row.starts_with("vasp.") {
            return Some(Format::VaspOutcar);
        }
        counts |= row.starts_with("ions per type");
        lattice |= row.starts_with("direct lattice vectors");
        let key = row.split([' ', '\t', ',']).next().unwrap_or_default();
        system |= key.eq_ignore_ascii_case("&system");
        positions |= key.eq_ignore_ascii_case("ATOMIC_POSITIONS");
        subsys |= key.eq_ignore_ascii_case("&SUBSYS");
        cp2k |= key.eq_ignore_ascii_case("&FORCE_EVAL") || key.eq_ignore_ascii_case("&COORD");
    }
    if counts && lattice {
        Some(Format::VaspOutcar)
    } else if system && positions {
        Some(Format::EspressoInput)
    } else if subsys && cp2k {
        Some(Format::Cp2kInput)
    } else {
        None
    }
}

pub(super) fn read(format: Format, text: &str) -> Result<QcFile, Error> {
    let mut frames = Frames::default();
    match format {
        Format::VaspOutcar => vasp::outcar(text, &mut frames)?,
        Format::VaspXml => vasp::xml(text, &mut frames)?,
        Format::EspressoInput => espresso::input(text, &mut frames)?,
        Format::EspressoOutput => espresso::output(text, &mut frames)?,
        Format::Cp2kInput => cp2k::read(text, &mut frames)?,
        _ => return Err(Error::Unsupported("Expected a periodic calculation".into())),
    }
    frames.finish(format)
}

#[derive(Default)]
struct Frames {
    charge: Option<i32>,
    mult: Option<u32>,
    count: usize,
    last: Option<Step>,
    partial: bool,
}

impl Frames {
    fn keep(&mut self, atoms: &[Atom], positions: Vec<Vector>, cell: Cell) -> Result<(), Error> {
        if atoms.is_empty() || atoms.len() != positions.len() {
            return Err(Error::Invalid("Expected one position for each atom".into()));
        }
        crate::crystal::validate_cell(cell).map_err(|e| Error::Invalid(e.to_string()))?;
        let charge = self.charge.unwrap_or(0);
        let mult = self
            .mult
            .unwrap_or_else(|| lowest_multiplicity(atoms, charge));
        self.last = Some(Step {
            frame: frame(atoms, positions, charge, mult)?,
            cell: Some(cell),
            energy_hartree: None,
            label: None,
        });
        self.count += 1;
        self.partial = false;
        Ok(())
    }

    fn finish(self, format: Format) -> Result<QcFile, Error> {
        let step = self.last.ok_or_else(|| {
            Error::Invalid(format!(
                "{} has no complete geometry with a unit cell",
                format.name()
            ))
        })?;
        let mut warnings = Vec::new();
        if self.count > 1 {
            warnings.push(format!(
                "Read the last of {} complete geometries",
                self.count
            ));
        }
        if self.partial {
            warnings.push(
                "The file ended during the next geometry. Kept the last complete geometry.".into(),
            );
        }
        if self.charge.is_none() {
            warnings.push("No explicit charge was read. Assumed a neutral cell.".into());
        }
        if self.mult.is_none() {
            warnings.push("No multiplicity was given. Assumed the lowest spin state.".into());
        }
        Ok(QcFile {
            format,
            program: None,
            program_version: None,
            jobs: vec![Job {
                index: 0,
                kind: JobKind::Geometry,
                method: None,
                basis: None,
                keywords: Vec::new(),
                completion: None,
                separate_reference: false,
                steps: vec![step],
                result: None,
            }],
            warnings,
        })
    }
}

fn number(word: &str) -> Option<f64> {
    word.parse::<f64>()
        .or_else(|_| word.replace(['D', 'd'], "E").parse())
        .ok()
        .filter(|v| v.is_finite())
}

// A calculation can stop between components. A bad component is still an error.
fn partial_vector(row: &str) -> bool {
    let mut words = row.split_whitespace();
    words.clone().nth(2).is_none() && words.all(|word| number(word).is_some())
}

fn vector<'a>(mut words: impl Iterator<Item = &'a str>) -> Option<Vector> {
    Some([
        number(words.next()?)?,
        number(words.next()?)?,
        number(words.next()?)?,
    ])
}

fn cartesian([a, b, c]: Cell, [u, v, w]: Vector) -> Vector {
    let [ax, ay, az] = a.map(|x| x * u);
    let [bx, by, bz] = b.map(|x| x * v);
    let [cx, cy, cz] = c.map(|x| x * w);
    [ax + bx + cx, ay + by + cy, az + bz + cz]
}

fn atom_count(count: usize) -> Result<usize, Error> {
    match count {
        0 => Err(Error::Invalid("Expected at least one atom".into())),
        1..=MAX_FRAME_ATOMS => Ok(count),
        _ => Err(Error::Unsupported(format!(
            "At most {MAX_FRAME_ATOMS} atoms can be read"
        ))),
    }
}
