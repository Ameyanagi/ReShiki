//! Imported scalar fields and the surface displayed on their molecular model.

// The grid dimensions and sample count are checked when a field is created.
#![allow(clippy::indexing_slicing)]

use super::{Look, Snapshot, draw, mesh};
use reshiki_qcdata::Frame;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;

/// Limit samples across all fields stored with one model (32 MB as f32).
pub const MAX_VALUES: usize = 8_000_000;
pub const MAX_FIELDS: usize = 64;
pub const MAX_PANELS: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Scalar,
    Density,
    Potential,
    Orbital,
}

/// The voxel origin and the full three voxel vectors, in ångströms.
/// Samples run with the first axis fastest, as in the mesh lattice.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lattice {
    pub origin: [f64; 3],
    pub axes: [[f64; 3]; 3],
    pub size: [usize; 3],
}

impl Lattice {
    pub fn sample_count(self) -> Option<usize> {
        let padded = self.size.into_iter().try_fold(1usize, |n, side| {
            (side >= 2).then_some(())?;
            n.checked_mul(side.checked_add(2)?)
        })?;
        if padded > mesh::MAX_FIXED_SAMPLES
            || self
                .origin
                .into_iter()
                .chain(self.axes.into_iter().flatten())
                .any(|v| !v.is_finite())
            || !self.interchange().is_some_and(|(det, inverse)| {
                det.is_finite() && inverse.into_iter().flatten().all(f64::is_finite)
            })
        {
            return None;
        }
        // The renderer ultimately stores positions in f32 drawing coordinates.
        for corner in 0..8 {
            let point = self.point(std::array::from_fn(|i| {
                if corner & (1 << i) == 0 {
                    0.
                } else {
                    (self.size[i] - 1) as f64
                }
            }));
            if point.into_iter().any(|v| v.abs() > 10_000.) {
                return None;
            }
        }
        Some(self.size.into_iter().product())
    }

    fn point(self, p: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| {
            self.origin[i] + (0..3).map(|j| p[j] * self.axes[j][i]).sum::<f64>()
        })
    }

    fn interchange(self) -> Option<(f64, [[f64; 3]; 3])> {
        let [a, b, c] = self.axes;
        let cross = |p: [f64; 3], q: [f64; 3]| {
            std::array::from_fn(|i| {
                let j = (i + 1) % 3;
                let k = (i + 2) % 3;
                p[j] * q[k] - p[k] * q[j]
            })
        };
        let cofactors = [cross(b, c), cross(c, a), cross(a, b)];
        let determinant: f64 = (0..3).map(|i| a[i] * cofactors[0][i]).sum();
        (determinant != 0.).then(|| {
            (
                determinant,
                cofactors.map(|row| row.map(|v| v / determinant)),
            )
        })
    }

    /// Compare the origin and the far end of each voxel axis in Å. Text
    /// writers may round the same grid to different decimal precisions.
    pub fn matches(self, other: Self) -> bool {
        self.size == other.size
            && self
                .origin
                .into_iter()
                .zip(other.origin)
                .all(|(a, b)| (a - b).abs() <= 1e-4)
            && self
                .axes
                .into_iter()
                .zip(other.axes)
                .zip(self.size)
                .all(|((a, b), n)| {
                    a.into_iter()
                        .zip(b)
                        .all(|(x, y)| (x - y).abs() * (n - 1) as f64 <= 1e-4)
                })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldData {
    pub label: String,
    pub kind: Kind,
    pub lattice: Lattice,
    pub values: Vec<f32>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "FieldData")]
pub struct Field {
    #[serde(flatten)]
    data: FieldData,
    #[serde(skip)]
    id: [u8; 32],
    #[serde(skip)]
    peak: f32,
}

impl PartialEq for Field {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.data.kind == other.data.kind
            && self.data.label == other.data.label
    }
}

impl Eq for Field {}

impl std::fmt::Debug for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Field")
            .field("label", &self.data.label)
            .field("lattice", &self.data.lattice)
            .field("kind", &self.data.kind)
            .finish_non_exhaustive()
    }
}

impl TryFrom<FieldData> for Field {
    type Error = &'static str;

    fn try_from(data: FieldData) -> Result<Self, Self::Error> {
        if data.lattice.sample_count() != Some(data.values.len()) {
            return Err("The cube field has an invalid voxel grid or sample count");
        }
        let mut hash = Sha256::new();
        for n in data.lattice.size {
            hash.update((n as u64).to_le_bytes());
        }
        for v in data
            .lattice
            .origin
            .into_iter()
            .chain(data.lattice.axes.into_iter().flatten())
        {
            hash.update(v.to_le_bytes());
        }
        let mut peak = 0_f32;
        for &v in &data.values {
            if !v.is_finite() {
                return Err("The cube field contains a non-finite sample");
            }
            peak = peak.max(v.abs());
            hash.update(v.to_le_bytes());
        }
        Ok(Self {
            data,
            id: hash.finalize().into(),
            peak,
        })
    }
}

impl Field {
    pub fn data(&self) -> &FieldData {
        &self.data
    }

    pub fn peak(&self) -> f32 {
        self.peak
    }

    pub fn isovalue(&self) -> f32 {
        let preferred = if self.data.kind == Kind::Density {
            0.002
        } else {
            0.05
        };
        if preferred < self.peak {
            preferred
        } else if self.peak / 4. > 0. {
            self.peak / 4.
        } else {
            preferred
        }
    }

    /// Trilinear interpolation in grid coordinates. Roundoff at the outer
    /// faces is clamped to the first or last sample.
    fn sample(&self, point: [f64; 3]) -> f32 {
        let [nx, ny, _] = self.data.lattice.size;
        let point: [(usize, f64); 3] = std::array::from_fn(|i| {
            let p = point[i].clamp(0., (self.data.lattice.size[i] - 1) as f64);
            let lower = (p as usize).min(self.data.lattice.size[i] - 2);
            (lower, p - lower as f64)
        });
        let [(x, fx), (y, fy), (z, fz)] = point;
        let at = |dx, dy, dz| f64::from(self.data.values[x + dx + nx * (y + dy + ny * (z + dz))]);
        let lerp = |a, b, t| (1. - t) * a + t * b;
        let layer = |dz| {
            lerp(
                lerp(at(0, 0, dz), at(1, 0, dz), fx),
                lerp(at(0, 1, dz), at(1, 1, dz), fx),
                fy,
            )
        };
        lerp(layer(0), layer(1), fz) as f32
    }
}

/// A cube field placed on the model. ESP stores the index of the potential
/// field and the symmetric range used to colour the density isosurface.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub field: usize,
    pub iso: f32,
    pub look: Look,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub esp: Option<Esp>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Esp {
    pub field: usize,
    pub limit: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub placement: Placement,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Snapshot>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    pub geometry: Arc<Frame>,
    pub fields: Vec<Arc<Field>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed: Option<Placement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Snapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<Panel>,
}

impl Volume {
    pub fn validate(&self) -> Result<(), String> {
        self.geometry.validate().map_err(|e| e.to_string())?;
        if self.fields.is_empty()
            || self.fields.len() > MAX_FIELDS
            || self.sample_count() > MAX_VALUES
        {
            return Err("The 3D model has an invalid cube field count".into());
        }
        if self.panels.len() > MAX_PANELS
            || self
                .placed
                .iter()
                .chain(self.panels.iter().map(|panel| &panel.placement))
                .any(|&p| {
                    self.build_placement(p).is_none()
                        || p.esp
                            .is_some_and(|esp| !esp.limit.is_finite() || esp.limit <= 0.)
                })
        {
            return Err("The 3D model has an invalid cube surface placement".into());
        }
        Ok(())
    }

    pub(crate) fn sample_count(&self) -> usize {
        self.fields.iter().map(|f| f.data.values.len()).sum()
    }

    pub(crate) fn payloads(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.fields.iter().map(|field| {
            (
                Arc::as_ptr(field) as usize,
                std::mem::size_of_val(field.data.values.as_slice()),
            )
        })
    }

    pub fn placement(&self, field: usize) -> Option<Placement> {
        Some(Placement {
            field,
            iso: self.fields.get(field)?.isovalue(),
            look: Look {
                fill: super::Fill::Solid,
                mesh: false,
                opacity: 100,
            },
            esp: None,
        })
    }

    pub fn matches(&self, points: &[(&str, [f32; 3])]) -> bool {
        points.len() == self.geometry.numbers.len()
            && points.len() == self.geometry.positions_angstrom.len()
            && points
                .iter()
                .zip(&self.geometry.numbers)
                .zip(&self.geometry.positions_angstrom)
                .all(|((point, &number), pos)| {
                    number
                        .checked_sub(1)
                        .and_then(|n| crate::editing::ELEMENTS.get(usize::from(n)))
                        == Some(&point.0)
                        && point
                            .1
                            .into_iter()
                            .zip(pos)
                            .all(|(a, b)| (f64::from(a) - b).abs() <= 1e-4)
                })
    }

    /// Match cube geometries even when their atom records are reordered.
    pub fn same_geometry(&self, other: &Self) -> bool {
        const TOLERANCE: f64 = 1e-4;
        let a = &self.geometry;
        let b = &other.geometry;
        if a.numbers.len() != b.numbers.len() {
            return false;
        }
        let mut atoms: Vec<_> = a
            .numbers
            .iter()
            .copied()
            .zip(&a.positions_angstrom)
            .collect();
        atoms.sort_unstable_by(|(a, p), (b, q)| a.cmp(b).then_with(|| p[0].total_cmp(&q[0])));
        let mut used = vec![false; atoms.len()];
        b.numbers
            .iter()
            .copied()
            .zip(&b.positions_angstrom)
            .all(|(number, point)| {
                let lower = atoms.partition_point(|&(current, p)| {
                    current < number || (current == number && p[0] < point[0] - TOLERANCE)
                });
                let candidate = atoms
                    .iter()
                    .enumerate()
                    .skip(lower)
                    .take_while(|(_, (current, p))| {
                        *current == number && p[0] <= point[0] + TOLERANCE
                    })
                    .find(|(i, (_, p))| {
                        !used[*i] && p.iter().zip(point).all(|(a, b)| (a - b).abs() <= TOLERANCE)
                    });
                if let Some((i, _)) = candidate {
                    used[i] = true;
                    true
                } else {
                    false
                }
            })
    }

    pub fn pair(&self, density: usize, potential: usize) -> Option<(&Arc<Field>, &Arc<Field>)> {
        let a = self.fields.get(density)?;
        let b = self.fields.get(potential)?;
        (density != potential
            && a.data.kind != Kind::Potential
            && a.data.kind != Kind::Orbital
            && b.data.kind != Kind::Density
            && b.data.kind != Kind::Orbital
            && a.data.lattice.matches(b.data.lattice))
        .then_some((a, b))
    }

    /// Prefer named density and ESP fields if several pairs are available.
    pub fn mapping(&self, field: usize) -> Option<(usize, usize)> {
        let picked = self.fields.get(field)?.data.kind;
        if picked == Kind::Orbital {
            return None;
        }
        let matches = |density, potential| self.pair(density, potential);
        let order = |kind: Kind| {
            (0..self.fields.len())
                .filter(move |&i| self.fields[i].data.kind == kind)
                .chain(
                    (0..self.fields.len())
                        .filter(move |&i| self.fields[i].data.kind == Kind::Scalar),
                )
        };
        if picked == Kind::Potential {
            order(Kind::Density)
                .find(|&i| matches(i, field).is_some())
                .map(|i| (i, field))
        } else {
            order(Kind::Potential)
                .find(|&i| matches(field, i).is_some())
                .map(|i| (field, i))
        }
    }

    pub fn build(&self) -> Option<Build> {
        self.build_placement(self.placed?)
    }

    fn build_placement(&self, placed: Placement) -> Option<Build> {
        let field = Arc::clone(self.fields.get(placed.field)?);
        let esp = match placed.esp {
            Some(esp) => Some(Arc::clone(self.pair(placed.field, esp.field)?.1)),
            None => None,
        };
        (placed.iso.is_finite() && placed.iso > 0.).then_some(Build {
            field,
            iso: placed.iso,
            esp,
        })
    }

    /// Attach new fields and return the first imported field's index.
    pub fn append(&mut self, fields: Vec<Arc<Field>>) -> Result<usize, &'static str> {
        let first = fields.first().ok_or("The cube has no fields")?;
        let selected = self
            .fields
            .iter()
            .position(|field| field == first)
            .unwrap_or(self.fields.len());
        let added: Vec<_> = fields
            .into_iter()
            .filter(|field| !self.fields.contains(field))
            .collect();
        if self.fields.len() + added.len() > MAX_FIELDS
            || self.sample_count() + added.iter().map(|f| f.data.values.len()).sum::<usize>()
                > MAX_VALUES
        {
            return Err("The 3D model has reached its cube field limit");
        }
        self.fields.extend(added);
        Ok(selected)
    }
}

#[cfg_attr(target_arch = "wasm32", derive(Serialize, Deserialize))]
pub struct Build {
    field: Arc<Field>,
    iso: f32,
    esp: Option<Arc<Field>>,
}

impl Build {
    pub fn identity(&self) -> ([u8; 32], u32, Option<[u8; 32]>) {
        (
            self.field.id,
            self.iso.to_bits(),
            self.esp.as_ref().map(|f| f.id),
        )
    }

    pub fn meshes(self, atoms: usize) -> Result<Arc<[mesh::Mesh; 2]>, String> {
        if !self.iso.is_finite() || self.iso <= 0. {
            return Err("The cube isovalue must be finite and positive".into());
        }
        let lattice = self.field.data.lattice;
        if self
            .esp
            .as_ref()
            .is_some_and(|esp| !lattice.matches(esp.data.lattice))
        {
            return Err("The density and ESP cubes use different grids".into());
        }
        let (determinant, inverse) = lattice
            .interchange()
            .ok_or("The cube axes are degenerate")?;
        let grid = mesh::Grid {
            origin: [0.; 3],
            step: 1.,
            size: lattice.size,
        };
        let mut mesh = mesh::isosurface_lattice(grid, self.iso, &self.field.data.values)
            .ok_or("Too many triangles at this isovalue. Try a higher isovalue.")?;
        if self.esp.is_some() {
            let mut phase = mesh.positive.iter();
            mesh.triangles.retain(|_| phase.next() == Some(&true));
            mesh.positive = vec![true; mesh.triangles.len()];
        }
        for point in &mut mesh.positions {
            *point = lattice.point(point.map(f64::from)).map(|v| v as f32);
        }
        // The inverse transpose transforms lattice normals into Cartesian ones.
        for normal in &mut mesh.normals {
            let n: [f64; 3] =
                std::array::from_fn(|i| (0..3).map(|j| inverse[j][i] * f64::from(normal[j])).sum());
            let length = n[0].hypot(n[1]).hypot(n[2]);
            if length > 0. {
                *normal = n.map(|v| (v / length) as f32);
            }
        }
        if determinant < 0. {
            for triangle in &mut mesh.triangles {
                triangle.swap(1, 2);
            }
        }
        let normal = mesh::simplify(&mesh, draw::DETAIL[0]);
        let turning = mesh::simplify(&normal, draw::turning_detail(atoms));
        let mut meshes = [normal, turning];
        if let Some(esp) = self.esp {
            let grid = esp.data.lattice;
            let (_, inverse) = grid
                .interchange()
                .ok_or("The ESP cube axes are degenerate")?;
            for mesh in &mut meshes {
                mesh.esp = mesh
                    .positions
                    .iter()
                    .map(|point| {
                        let offset: [f64; 3] =
                            std::array::from_fn(|i| f64::from(point[i]) - grid.origin[i]);
                        esp.sample(inverse.map(|row| (0..3).map(|i| row[i] * offset[i]).sum()))
                    })
                    .collect();
            }
        }
        Ok(Arc::new(meshes))
    }
}

/// Red for negative potential, blue for positive, grey at zero.
pub fn esp_color(t: f32) -> [u8; 3] {
    let neutral = [230., 230., 230.];
    let end = if t < 0.5 {
        [170., 25., 38.]
    } else {
        [29., 72., 170.]
    };
    std::array::from_fn(|i| {
        (neutral[i] + (end[i] - neutral[i]) * (2. * t - 1.).abs()).round() as u8
    })
}

#[cfg(test)]
mod tests;
