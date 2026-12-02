//! Gaussian cube files store a geometry and one or more sampled scalar fields.

// Grid dimensions and sample indices are validated before transposition.
#![allow(clippy::indexing_slicing)]

use super::{Error, MAX_FILE_BYTES};
use reshiki_model::models3d::surface::volume::{
    Field, FieldData, Kind, Lattice, MAX_FIELDS, MAX_VALUES,
};
use reshiki_qcdata::{ANGSTROM_PER_BOHR, Frame, MAX_FRAME_ATOMS};
use std::sync::Arc;

#[derive(Debug)]
pub struct Cube {
    pub comments: [String; 2],
    pub geometry: Arc<Frame>,
    pub fields: Vec<Arc<Field>>,
}

/// Read the two comment lines, Cartesian grid and atoms, and interleaved
/// voxel values. MO indices may wrap onto multiple lines.
pub fn read(name: &str, bytes: &[u8]) -> Result<Cube, Error> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(Error::Unsupported("The cube file exceeds 128 MB".into()));
    }
    let content = std::str::from_utf8(bytes)
        .map_err(|_| Error::Invalid("The cube file is not UTF-8 text".into()))?;
    let mut lines = content.lines().enumerate();
    let comments = [
        line(&mut lines)?.1.to_owned(),
        line(&mut lines)?.1.to_owned(),
    ];
    let (at, header) = line(&mut lines)?;
    let mut header = header.split_ascii_whitespace();
    let natoms = integer(header.next(), at, "atom count")?;
    let count = natoms.unsigned_abs() as usize;
    if count == 0 || count > MAX_FRAME_ATOMS {
        return Err(Error::at(
            at,
            "The cube needs between 1 and 10,000 atom records",
        ));
    }
    let origin = point(&mut header, at)?;
    let nval = match header.next() {
        Some(value) => integer(Some(value), at, "field count")?,
        None => 1,
    };
    if header.next().is_some() || (natoms < 0 && nval != 1) {
        return Err(Error::at(at, "Invalid cube origin or field count"));
    }
    let mut axes = [[0.; 3]; 3];
    let mut signed = [0; 3];
    for (axis, count) in axes.iter_mut().zip(&mut signed) {
        let (at, row) = line(&mut lines)?;
        let mut row = row.split_ascii_whitespace();
        *count = integer(row.next(), at, "voxel count")?;
        *axis = point(&mut row, at)?;
        if row.next().is_some() || count.unsigned_abs() < 2 {
            return Err(Error::at(
                at,
                "A cube voxel axis needs a count of at least two and three coordinates",
            ));
        }
    }
    let scale = if signed.iter().all(|n| *n > 0) {
        ANGSTROM_PER_BOHR
    } else if signed.iter().all(|n| *n < 0) {
        1.
    } else {
        return Err(Error::at(
            at,
            "Cube voxel counts must use the same unit sign",
        ));
    };
    let scale_point = |p: [f64; 3]| p.map(|v| v * scale);
    let lattice = Lattice {
        origin: scale_point(origin),
        axes: axes.map(scale_point),
        size: signed.map(|n| n.unsigned_abs() as usize),
    };
    let voxels = lattice.sample_count().ok_or_else(|| {
        Error::Unsupported("The cube voxel grid is too large or degenerate".into())
    })?;
    let mut geometry = Frame {
        numbers: Vec::with_capacity(count),
        positions_angstrom: Vec::with_capacity(count),
        isotopes: vec![],
        masses_amu: vec![],
        charge: 0,
        multiplicity: 1,
        drawing_atoms: vec![],
    };
    for _ in 0..count {
        let (at, row) = line(&mut lines)?;
        let mut row = row.split_ascii_whitespace();
        let number = integer(row.next(), at, "atomic number")?;
        let _charge = real(row.next(), at, "nuclear charge")?;
        let position = scale_point(point(&mut row, at)?);
        if row.next().is_some()
            || !(0..=118).contains(&number)
            || position.into_iter().any(|v| v.abs() > 10_000.)
        {
            return Err(Error::at(at, "Invalid cube atom record"));
        }
        // Atomic number zero marks a dummy centre, which has no model atom.
        if number != 0 {
            geometry.numbers.push(number as u8);
            geometry.positions_angstrom.push(position);
        }
    }
    if geometry.numbers.is_empty() {
        return Err(Error::Invalid("The cube has no atoms to draw".into()));
    }
    let mut samples =
        lines.flat_map(|(i, row)| row.split_ascii_whitespace().map(move |s| (i + 1, s)));
    let (nval, first_index_line) = if natoms < 0 {
        let (at, count) = samples
            .next()
            .ok_or_else(|| Error::Invalid("The cube is missing its orbital indices".into()))?;
        (integer(Some(count), at, "orbital count")?, at)
    } else {
        (nval, at)
    };
    let fields = usize::try_from(nval)
        .ok()
        .filter(|&n| (1..=MAX_FIELDS).contains(&n) && voxels <= MAX_VALUES / n)
        .ok_or_else(|| {
            Error::at(
                first_index_line,
                "The cube field count or sample count exceeds the limit",
            )
        })?;
    let mut indices = Vec::new();
    if natoms < 0 {
        for _ in 0..fields {
            let (at, token) = sample_token(&mut samples)?;
            indices.push(integer(Some(token), at, "orbital index")?);
        }
    }

    let kind = if natoms < 0 {
        Kind::Orbital
    } else {
        kind(name, &comments)
    };
    let mut data = vec![Vec::new(); fields];
    let [nx, ny, nz] = lattice.size;
    // File order is axis 3 fastest. Transpose each field to the mesher's order.
    for offset in 0..voxels {
        let x = offset / (ny * nz);
        let y = offset / nz % ny;
        let z = offset % nz;
        let target = x + nx * (y + ny * z);
        for values in &mut data {
            let (at, token) = sample_token(&mut samples)?;
            let value = real(Some(token), at, "voxel sample")? as f32;
            if !value.is_finite() {
                return Err(Error::at(
                    at,
                    "Cube voxel sample is outside the supported range",
                ));
            }
            if values.is_empty() {
                *values = vec![0.; voxels];
            }
            values[target] = value;
        }
    }
    if let Some((at, _)) = samples.next() {
        return Err(Error::at(
            at,
            "The cube has more values than its grid and field count specify",
        ));
    }
    let fields = data
        .into_iter()
        .enumerate()
        .map(|(i, values)| {
            let label = if let Some(index) = indices.get(i) {
                format!("{name} · MO {index}")
            } else if fields > 1 {
                format!("{name} · Field {}", i + 1)
            } else {
                name.to_owned()
            };
            Field::try_from(FieldData {
                label,
                kind,
                lattice,
                values,
            })
            .map(Arc::new)
            .map_err(|error| Error::Invalid(error.into()))
        })
        .collect::<Result<_, _>>()?;
    Ok(Cube {
        comments,
        geometry: Arc::new(geometry),
        fields,
    })
}

fn sample_token<'a>(
    samples: &mut impl Iterator<Item = (usize, &'a str)>,
) -> Result<(usize, &'a str), Error> {
    samples.next().ok_or_else(|| {
        Error::Invalid("The cube ends before all its voxel samples or orbital indices".into())
    })
}

fn line<'a>(lines: &mut impl Iterator<Item = (usize, &'a str)>) -> Result<(usize, &'a str), Error> {
    lines
        .next()
        .map(|(i, row)| (i + 1, row))
        .ok_or_else(|| Error::Invalid("The cube header or atom list is incomplete".into()))
}

fn integer(token: Option<&str>, line: usize, name: &str) -> Result<i32, Error> {
    token
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| Error::at(line, format!("Invalid cube {name}")))
}

fn real(token: Option<&str>, line: usize, name: &str) -> Result<f64, Error> {
    token
        .and_then(|s| {
            if s.contains(['D', 'd']) {
                s.replace(['D', 'd'], "E").parse::<f64>().ok()
            } else {
                s.parse::<f64>().ok()
            }
        })
        .filter(|v| v.is_finite())
        .ok_or_else(|| Error::at(line, format!("Invalid cube {name}")))
}

fn point<'a>(tokens: &mut impl Iterator<Item = &'a str>, at: usize) -> Result<[f64; 3], Error> {
    let mut point = [0.; 3];
    for v in &mut point {
        *v = real(tokens.next(), at, "coordinate")?;
    }
    Ok(point)
}

fn kind(name: &str, comments: &[String; 2]) -> Kind {
    let description = format!("{name} {} {}", comments[0], comments[1]).to_ascii_lowercase();
    let words = || description.split(|c: char| !c.is_ascii_alphanumeric());
    if words().any(|w| matches!(w, "esp" | "elpot" | "mep"))
        || description.contains("electrostatic potential")
    {
        Kind::Potential
    } else if words().any(|w| matches!(w, "density" | "eldens" | "scfp")) {
        Kind::Density
    } else if words().any(|w| matches!(w, "orbital" | "homo" | "lumo")) {
        Kind::Orbital
    } else {
        Kind::Scalar
    }
}

#[cfg(test)]
mod tests;
