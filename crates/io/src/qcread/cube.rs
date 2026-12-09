//! Gaussian cube files store a geometry and one or more sampled scalar fields.

// Grid dimensions and sample indices are validated before transposition.
#![allow(clippy::indexing_slicing)]

use super::Error;

pub const MAX_FILE_BYTES: usize = 512 * 1024 * 1024;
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
    pub warning: Option<String>,
}

/// Read the two comment lines, Cartesian grid and atoms, and interleaved
/// voxel values. MO indices may wrap onto multiple lines.
pub fn read(name: &str, bytes: &[u8]) -> Result<Cube, Error> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(Error::Unsupported("The cube file exceeds 512 MB".into()));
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
    // The first voxel count is the unit flag, including files with mixed signs.
    let scale = if signed[0] > 0 { ANGSTROM_PER_BOHR } else { 1. };
    let scale_point = |p: [f64; 3]| p.map(|v| v * scale);
    let original = Lattice {
        origin: scale_point(origin),
        axes: axes.map(scale_point),
        size: signed.map(|n| n.unsigned_abs() as usize),
    };
    let [nx, ny, nz] = original.size;
    let yz = ny
        .checked_mul(nz)
        .ok_or_else(|| Error::at(at, "Cube voxel count overflows"))?;
    let voxels = nx
        .checked_mul(yz)
        .ok_or_else(|| Error::at(at, "Cube voxel count overflows"))?;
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
    geometry.multiplicity = 1 + geometry.numbers.iter().map(|&z| u32::from(z)).sum::<u32>() % 2;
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
        .filter(|&n| (1..=MAX_FIELDS).contains(&n))
        .ok_or_else(|| Error::at(first_index_line, "The cube field count exceeds the limit"))?;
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
    let lattice = original.for_import(MAX_VALUES / fields).ok_or_else(|| {
        Error::Unsupported(
            "The cube voxel grid is degenerate or outside the supported coordinates".into(),
        )
    })?;
    let warning = (lattice.size != original.size).then(|| {
        let dimensions = |[x, y, z]: [usize; 3]| format!("{x} × {y} × {z}");
        format!(
            "Reduced the cube grid from {} to {} samples",
            dimensions(original.size),
            dimensions(lattice.size)
        )
    });
    let kept = lattice.size.into_iter().product();
    let mut data = vec![vec![0.; kept]; fields];
    let [width, height, depth] = lattice.size;
    // File order is axis 3 fastest. Transpose the retained samples while reading.
    for offset in 0..voxels {
        let target = (|| {
            let x = reduced_index(offset / yz, nx, width)?;
            let y = reduced_index(offset / nz % ny, ny, height)?;
            let z = reduced_index(offset % nz, nz, depth)?;
            Some(x + width * (y + height * z))
        })();
        for values in &mut data {
            let (at, token) = sample_token(&mut samples)?;
            let value = real(Some(token), at, "voxel sample")? as f32;
            if !value.is_finite() {
                return Err(Error::at(
                    at,
                    "Cube voxel sample is outside the supported range",
                ));
            }
            if let Some(target) = target {
                values[target] = value;
            }
        }
    }
    if let Some((at, _)) = samples.next() {
        return Err(Error::at(
            at,
            "The cube has more values than its grid and field count specify",
        ));
    }
    let gradient = natoms > 0
        && fields == 4
        && comments
            .iter()
            .any(|s| terms(s).any(|word| word.eq_ignore_ascii_case("gradient")));
    let fields = data
        .into_iter()
        .enumerate()
        .map(|(i, values)| {
            let label = if let Some(index) = indices.get(i) {
                format!("{name} · MO {index}")
            } else if gradient {
                format!(
                    "{name} · {}",
                    ["Value", "Gradient X", "Gradient Y", "Gradient Z"][i]
                )
            } else if fields > 1 {
                format!("{name} · Field {}", i + 1)
            } else {
                name.to_owned()
            };
            Field::try_from(FieldData {
                label,
                kind: if gradient && i > 0 {
                    Kind::Gradient
                } else {
                    kind
                },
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
        warning,
    })
}

/// One orbital as a Gaussian cube, the inverse of [`read`], in the MO-index form so
/// it opens as an orbital. See [`write_scalar`] for the layout.
pub fn write_orbital(
    comments: [&str; 2],
    atoms: (&[u8], &[[f64; 3]]),
    lattice: &Lattice,
    index: u32,
    values: &[f32],
) -> String {
    write(comments, atoms, lattice, Some(index), values)
}

/// One scalar field, such as a density or potential, as a Gaussian cube: coordinates in
/// bohr, `values` with the first axis fastest (as in [`Lattice`]) written with the
/// third axis fastest, six per line. The comments name the field for [`read`].
pub fn write_scalar(
    comments: [&str; 2],
    atoms: (&[u8], &[[f64; 3]]),
    lattice: &Lattice,
    values: &[f32],
) -> String {
    write(comments, atoms, lattice, None, values)
}

fn write(
    comments: [&str; 2],
    (numbers, positions): (&[u8], &[[f64; 3]]),
    lattice: &Lattice,
    index: Option<u32>,
    values: &[f32],
) -> String {
    use std::fmt::Write;
    let [nx, ny, nz] = lattice.size;
    assert_eq!(values.len(), nx * ny * nz, "one value per lattice point");
    let bohr = |p: [f64; 3]| p.map(|v| v / ANGSTROM_PER_BOHR);
    let mut out = String::with_capacity(values.len() * 13 + 1024);
    for comment in comments {
        let _ = writeln!(out, "{}", comment.lines().next().unwrap_or_default());
    }
    let [x, y, z] = bohr(lattice.origin);
    // A negative count announces the MO-index line.
    let atoms = numbers.len() as i64 * if index.is_some() { -1 } else { 1 };
    let _ = writeln!(out, "{atoms:5} {x:12.6} {y:12.6} {z:12.6}");
    for (n, axis) in lattice.size.iter().zip(lattice.axes) {
        let [x, y, z] = bohr(axis);
        let _ = writeln!(out, "{n:5} {x:12.6} {y:12.6} {z:12.6}");
    }
    for (&number, &position) in numbers.iter().zip(positions) {
        let [x, y, z] = bohr(position);
        let charge = f64::from(number);
        let _ = writeln!(out, "{number:5} {charge:12.6} {x:12.6} {y:12.6} {z:12.6}");
    }
    if let Some(index) = index {
        let _ = writeln!(out, "{:5} {index:5}", 1);
    }
    for i in 0..nx {
        for j in 0..ny {
            for k in 0..nz {
                let _ = write!(out, " {:12.5E}", values[i + nx * (j + ny * k)]);
                if k % 6 == 5 || k + 1 == nz {
                    out.push('\n');
                }
            }
        }
    }
    out
}

/// Keep the source sample nearest each reduced grid point, including both endpoints.
fn reduced_index(index: usize, input_size: usize, output_size: usize) -> Option<usize> {
    if input_size == output_size {
        return Some(index);
    }
    // Use integer rounding in both directions. Products of cube axis counts can
    // exceed usize on wasm.
    let input = (input_size - 1) as u64;
    let output = (output_size - 1) as u64;
    let index = index as u64;
    let target = (index * output + input / 2) / input;
    let source = (target * input + output / 2) / output;
    (index == source).then_some(target as usize)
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

fn terms(description: &str) -> impl Iterator<Item = &str> {
    description.split(|c: char| !c.is_ascii_alphanumeric())
}

fn kind(name: &str, comments: &[String; 2]) -> Kind {
    [&comments[1], &comments[0], name]
        .into_iter()
        .find_map(|description| {
            let description = description.to_ascii_lowercase();
            let words = || terms(&description);
            if words().any(|w| matches!(w, "esp" | "elpot" | "mep"))
                || description.contains("electrostatic potential")
            {
                Some(Kind::Potential)
            } else if words().any(|w| matches!(w, "density" | "eldens" | "scfp")) {
                Some(Kind::Density)
            } else if words().any(|w| matches!(w, "orbital" | "homo" | "lumo")) {
                Some(Kind::Orbital)
            } else {
                None
            }
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
