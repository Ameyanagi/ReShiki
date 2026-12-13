// SPDX-License-Identifier: MIT OR Apache-2.0
//! Imported ACID scalar and Cartesian current density for one applied field.
//! See docs/plans/induced-current.md for the method and import conventions.

use reshiki::models3d::surface::volume::{Field, Kind};
use reshiki::qcdata::ANGSTROM_PER_BOHR;
use std::{fmt, sync::Arc};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    X,
    Y,
    #[default]
    Z,
}

impl Axis {
    pub(super) const ALL: [Self; 3] = [Self::X, Self::Y, Self::Z];
}

impl fmt::Display for Axis {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Data {
    pub scalar: Option<Arc<Field>>,
    pub arrows: Vec<Arrow>,
    pub axis: Axis,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Arrow {
    /// Cartesian sample position in angstroms.
    pub position: [f64; 3],
    /// Original Cartesian components in the source's units.
    pub vector: [f64; 3],
}

/// Use explicit filename suffixes so the file picker's order is immaterial.
/// Cube comments such as "current density" can trigger the density heuristic.
pub(super) fn prepare(fields: &[Arc<Field>], axis: Axis) -> Result<Data, String> {
    let first = fields
        .first()
        .ok_or("Select ACID.cube or Jx.cube, Jy.cube and Jz.cube.")?;
    let lattice = first.data().lattice;
    let (mut scalar, mut x, mut y, mut z) = (None, None, None, None);
    for field in fields {
        let data = field.data();
        if !lattice.matches(data.lattice) {
            return Err(
                "All current and ACID cubes must share the same origin, voxel axes and dimensions."
                    .into(),
            );
        }
        if !matches!(data.kind, Kind::Scalar | Kind::Density) {
            return Err(format!(
                "{} is not a scalar current component or ACID cube.",
                data.label
            ));
        }
        let name = data.label.to_ascii_lowercase();
        let stem = name
            .strip_suffix(".cube")
            .or_else(|| name.strip_suffix(".cub"))
            .unwrap_or(&name);
        let suffix = stem.rsplit(['_', '-', '.', ' ']).next().unwrap_or_default();
        let slot = match suffix {
            "acid" if data.values.iter().any(|&v| v < 0.) => {
                return Err("ACID requires a nonnegative scalar grid. Supply signed currents as Jx, Jy and Jz.".into());
            }
            "acid" => &mut scalar,
            "jx" => &mut x,
            "jy" => &mut y,
            "jz" => &mut z,
            _ => {
                return Err(format!(
                    "Unknown field {}. Name each single-field cube ACID.cube, Jx.cube, Jy.cube or Jz.cube.",
                    data.label
                ));
            }
        };
        if slot.replace(field).is_some() {
            return Err(format!("More than one cube was supplied for {suffix}."));
        }
    }
    let arrows = match (x, y, z) {
        (None, None, None) => Vec::new(),
        (Some(x), Some(y), Some(z)) => {
            let arrows = sample_arrows(x, y, z);
            if arrows.is_empty() && scalar.is_none() {
                return Err(
                    "The imported current is zero everywhere. There are no arrows to display."
                        .into(),
                );
            }
            arrows
        }
        _ => {
            return Err(
                "Select all three Cartesian components Jx.cube, Jy.cube and Jz.cube together."
                    .into(),
            );
        }
    };
    Ok(Data {
        scalar: scalar.cloned(),
        arrows,
        axis,
    })
}

// Fields are validated at construction and matching lattices have equal sizes.
// Keep a real sample at the largest |J| in each bin. A regular point stride
// could miss thin current paths between samples.
#[allow(clippy::indexing_slicing)]
fn sample_arrows(x: &Field, y: &Field, z: &Field) -> Vec<Arrow> {
    let lattice = x.data().lattice;
    let [nx, ny, nz] = lattice.size;
    let [bx, by, bz] = lattice.size.map(|n| n.min(8));
    let mut peaks = vec![(0., 0); bx * by * bz];
    let values = [x, y, z].map(|field| &field.data().values);
    let indices = |i: usize| [i % nx, i / nx % ny, i / (nx * ny)];
    for i in 0..values[0].len() {
        let [ix, iy, iz] = indices(i);
        let bin = ix * bx / nx + bx * (iy * by / ny + by * (iz * bz / nz));
        let magnitude_squared = values
            .map(|v| f64::from(v[i]).powi(2))
            .into_iter()
            .sum::<f64>();
        if magnitude_squared > peaks[bin].0 {
            peaks[bin] = (magnitude_squared, i);
        }
    }
    peaks
        .into_iter()
        .filter(|(magnitude, _)| *magnitude > 0.)
        .map(|(_, i)| Arrow {
            position: lattice.point(indices(i).map(|n| n as f64)),
            vector: values.map(|v| f64::from(v[i])),
        })
        .collect()
}

/// GIMIC's documented jvec.txt output, six Cartesian columns, positions in bohr.
/// https://gimic.readthedocs.io/en/latest/output.html
/// Two passes keep memory bounded for large files and also support plane grids.
pub(super) fn jvec(bytes: &[u8]) -> Result<Vec<Arrow>, String> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| "Choose a plain-text GIMIC jvec.txt file.")?;
    let samples = || {
        text.lines().enumerate().filter_map(|(i, line)| {
            let row = line.split('#').next()?.trim();
            if row.is_empty() {
                return None;
            }
            let mut columns = row.split_whitespace();
            let mut values = [0.; 6];
            let mut read = || {
                for value in &mut values {
                    let token = columns.next()?;
                    let n = token
                        .parse::<f64>()
                        .or_else(|_| token.replace(['D', 'd'], "E").parse())
                        .ok()?;
                    if !n.is_finite() {
                        return None;
                    }
                    *value = n;
                }
                if columns.next().is_some() {
                    return None;
                }
                let [x, y, z, jx, jy, jz] = values;
                let position = [x, y, z].map(|v| v * ANGSTROM_PER_BOHR);
                if position.iter().any(|v| v.abs() > 10000.) {
                    return None;
                }
                Some(Arrow {
                    position,
                    vector: [jx, jy, jz],
                })
            };
            Some(read().ok_or_else(|| {
                format!(
                    "jvec.txt line {} needs x y z in bohr and Jx Jy Jz as six finite numbers.",
                    i + 1
                )
            }))
        })
    };
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for sample in samples() {
        let p = sample?.position;
        for ((low, high), v) in lo.iter_mut().zip(&mut hi).zip(p) {
            *low = low.min(v);
            *high = high.max(v);
        }
    }
    let mut peaks = std::collections::BTreeMap::new();
    for sample in samples() {
        let arrow = sample?;
        let mut bin = [0u8; 3];
        for ((slot, value), (low, high)) in bin
            .iter_mut()
            .zip(arrow.position)
            .zip(lo.into_iter().zip(hi))
        {
            if high > low {
                *slot = ((8. * (value - low) / (high - low)) as u8).min(7);
            }
        }
        let [x, y, z] = arrow.vector;
        let magnitude = x.hypot(y).hypot(z);
        if magnitude > 0. {
            let best = peaks.entry(bin).or_insert((magnitude, arrow));
            if magnitude > best.0 {
                *best = (magnitude, arrow);
            }
        }
    }
    if peaks.is_empty() {
        return Err("No nonzero current vectors in jvec.txt.".into());
    }
    Ok(peaks.into_values().map(|(_, a)| a).collect())
}

#[cfg(test)]
mod tests;
