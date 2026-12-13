//! Imported scalar fields and the surface displayed on their molecular model.

// The grid dimensions and sample count are checked when a field is created.
#![allow(clippy::indexing_slicing)]

pub mod nci;
mod surface_esp;
pub mod topology;
pub use surface_esp::{crop_density, surface_esp};

use super::{Look, Snapshot, draw, mesh};
use reshiki_qcdata::Frame;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;

#[cfg(any(test, feature = "canvas-metrics"))]
thread_local! {
    pub static MATCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Limit samples across all fields stored with one model (32 MB as f32).
pub const MAX_VALUES: usize = 8_000_000;
pub(crate) const MAX_DRAWING_VALUES: usize = MAX_VALUES * 2;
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
    Gradient,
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
        self.within_mesh_budget()?;
        if self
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

    fn within_mesh_budget(self) -> Option<()> {
        let padded = self.size.into_iter().try_fold(1usize, |n, side| {
            (side >= 2).then_some(())?;
            n.checked_mul(side.checked_add(2)?)
        })?;
        (padded <= mesh::MAX_FIXED_SAMPLES).then_some(())
    }

    /// Fit large input lattices to the import budgets while preserving their bounds.
    pub fn for_import(self, value_budget: usize) -> Option<Self> {
        if self.size.into_iter().any(|n| n < 2) {
            return None;
        }
        let intervals = self.size.map(|n| n - 1);
        let mut spacing = 1;
        loop {
            let size = intervals.map(|n| 1 + (n / spacing).max(1));
            let mut lattice = Self { size, ..self };
            if lattice.within_mesh_budget().is_some()
                && size.into_iter().product::<usize>() <= value_budget
            {
                lattice.axes = std::array::from_fn(|i| {
                    let scale = intervals[i] as f64 / (size[i] - 1) as f64;
                    self.axes[i].map(|v| v * scale)
                });
                return lattice.sample_count().map(|_| lattice);
            }
            if size == [2; 3] {
                return None;
            }
            spacing = spacing.checked_mul(2)?;
        }
    }

    /// The position in Å of lattice coordinates `p`, in units of the axes.
    pub fn point(self, p: [f64; 3]) -> [f64; 3] {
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

    /// Whether the potential lattice contains the density lattice in Cartesian space.
    pub fn covers(self, density: Self) -> bool {
        if self.matches(density) {
            return true;
        }
        let Some((_, inverse)) = self.interchange() else {
            return false;
        };
        (0..8).all(|corner| {
            let position = density.point(std::array::from_fn(|i| {
                if corner & (1 << i) == 0 {
                    0.
                } else {
                    (density.size[i] - 1) as f64
                }
            }));
            inverse.iter().zip(self.size).all(|(axis, n)| {
                let index: f64 = (0..3)
                    .map(|i| axis[i] * (position[i] - self.origin[i]))
                    .sum();
                let tolerance = 1e-4 * axis[0].hypot(axis[1]).hypot(axis[2]);
                index >= -tolerance && index <= (n - 1) as f64 + tolerance
            })
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldData {
    pub label: String,
    pub kind: Kind,
    pub lattice: Lattice,
    #[serde(with = "samples_wire")]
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
            0.001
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

    fn at_vertices(&self, mesh: &mesh::Mesh) -> Result<Vec<f32>, String> {
        let grid = self.data.lattice;
        let (_, inverse) = grid
            .interchange()
            .ok_or("The colour grid axes are degenerate")?;
        Ok(mesh
            .positions
            .iter()
            .map(|point| {
                let offset: [f64; 3] =
                    std::array::from_fn(|i| f64::from(point[i]) - grid.origin[i]);
                self.sample(inverse.map(|row| (0..3).map(|i| row[i] * offset[i]).sum()))
            })
            .collect())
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f32>,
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
pub struct ComputedEsp {
    pub result: String,
    pub iso: f32,
    /// The density grid spacing in ångströms, after any grid-size retry.
    pub step: f32,
    pub density: usize,
    pub potential: usize,
}

impl ComputedEsp {
    fn owns(&self, field: usize) -> bool {
        field == self.density || field == self.potential
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Volume {
    pub geometry: Arc<Frame>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<Arc<Field>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placed: Option<Placement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<Snapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<Panel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub computed: Option<ComputedEsp>,
}

impl Volume {
    pub fn validate(&self) -> Result<(), String> {
        self.geometry.validate().map_err(|e| e.to_string())?;
        if (self.fields.is_empty() && self.computed.is_none())
            || self.fields.len() > MAX_FIELDS
            || self.sample_count() > MAX_VALUES
        {
            return Err("The 3D model has an invalid cube field count".into());
        }
        if let Some(esp) = &self.computed
            && (!esp.iso.is_finite()
                || esp.iso <= 0.
                || !esp.step.is_finite()
                || esp.step <= 0.
                || if self.needs_esp_fields() {
                    (esp.density, esp.potential) != (0, 1)
                } else {
                    !self
                        .pair(esp.density, esp.potential)
                        .is_some_and(|(density, potential)| {
                            density.data.kind == Kind::Density
                                && potential.data.kind == Kind::Potential
                        })
                })
        {
            return Err("The 3D model has an invalid computed ESP surface".into());
        }
        if self.panels.len() > MAX_PANELS
            || self
                .placed
                .iter()
                .chain(self.panels.iter().map(|panel| &panel.placement))
                .any(|&p| {
                    !self.valid_placement(p)
                        || self.iso_floor(p.field).is_some_and(|floor| p.iso < floor)
                        || p.esp
                            .and_then(|esp| esp.limit)
                            .is_some_and(|limit| !limit.is_finite() || limit <= 0.)
                })
        {
            return Err("The 3D model has an invalid cube surface placement".into());
        }
        Ok(())
    }

    fn valid_placement(&self, placed: Placement) -> bool {
        if let Some(esp) = self.computed.as_ref().filter(|_| self.needs_esp_fields()) {
            placed.iso.is_finite()
                && placed.iso > 0.
                && esp.owns(placed.field)
                && placed.esp.is_none_or(|mapping| {
                    placed.field == esp.density && mapping.field == esp.potential
                })
        } else {
            self.build_placement(placed).is_some()
        }
    }

    /// A saved ESP still awaiting its derived fields.
    pub fn needs_esp_fields(&self) -> bool {
        self.fields.is_empty() && self.computed.is_some()
    }

    /// This volume owns only its computed pair, either as grids or as a picture.
    pub fn computed_only(&self) -> bool {
        matches!(self.fields.len(), 0 | 2)
            && self
                .computed
                .as_ref()
                .is_some_and(|esp| (esp.density, esp.potential) == (0, 1))
    }

    pub(crate) fn restore_esp_fields(&mut self, source: &Self) -> bool {
        if source.fields.len() == 2
            && source.computed_only()
            && self.needs_esp_fields()
            && self.computed == source.computed
            && self.geometry == source.geometry
        {
            self.fields.clone_from(&source.fields);
            return true;
        }
        false
    }

    pub(crate) fn field_label(&self, index: usize) -> Option<&str> {
        if let Some(field) = self.fields.get(index) {
            return Some(&field.data.label);
        }
        let esp = self.computed.as_ref()?;
        match index {
            i if i == esp.density => Some(surface_esp::DENSITY_LABEL),
            i if i == esp.potential => Some(surface_esp::POTENTIAL_LABEL),
            _ => None,
        }
    }

    /// Number of resident grid samples.
    pub fn sample_count(&self) -> usize {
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
        let computed = self.computed.as_ref().filter(|esp| esp.density == field);
        Some(Placement {
            field,
            iso: computed.map_or(self.fields.get(field)?.isovalue(), |esp| esp.iso),
            look: Look {
                fill: super::Fill::Solid,
                mesh: false,
                opacity: 100,
            },
            esp: computed.map(|esp| Esp {
                field: esp.potential,
                limit: None,
            }),
        })
    }

    pub fn iso_floor(&self, field: usize) -> Option<f32> {
        self.computed
            .as_ref()
            .filter(|esp| esp.density == field)
            .map(|esp| esp.iso / 2.)
    }

    pub fn esp_units(&self, esp: Esp) -> EspUnits {
        if self
            .computed
            .as_ref()
            .is_some_and(|computed| computed.potential == esp.field)
        {
            EspUnits::KcalPerMol
        } else {
            EspUnits::Atomic
        }
    }

    pub fn matches(&self, points: &[(&str, [f32; 3])]) -> bool {
        #[cfg(any(test, feature = "canvas-metrics"))]
        MATCHES.set(MATCHES.get() + 1);
        Self::frame_matches(&self.geometry, points)
    }

    /// Match the ordered atomic identities and coordinates at the precision
    /// of a model stored in the drawing.
    pub fn frame_matches(frame: &Frame, points: &[(&str, [f32; 3])]) -> bool {
        points.len() == frame.numbers.len()
            && points.len() == frame.positions_angstrom.len()
            && points
                .iter()
                .zip(&frame.numbers)
                .zip(&frame.positions_angstrom)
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

    /// Return a geometry ordered like the model, allowing reordered cube atoms.
    pub fn geometry_for(&self, points: &[(&str, [f32; 3])]) -> Option<Arc<Frame>> {
        if self.matches(points) {
            return Some(Arc::clone(&self.geometry));
        }
        if points.len() != self.geometry.numbers.len() {
            return None;
        }
        let numbers = points
            .iter()
            .map(|(element, _)| {
                let index = crate::editing::ELEMENTS.iter().position(|s| s == element)?;
                u8::try_from(index + 1).ok()
            })
            .collect::<Option<_>>()?;
        let frame = Frame {
            numbers,
            positions_angstrom: points
                .iter()
                .map(|(_, point)| point.map(f64::from))
                .collect(),
            ..(*self.geometry).clone()
        };
        Self::same_geometry(&self.geometry, &frame).then(|| Arc::new(frame))
    }

    /// Whether two cube atom lists describe the same geometry, in either order.
    pub fn same_geometry(a: &Frame, b: &Frame) -> bool {
        const TOLERANCE: f64 = 1e-4;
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
            && matches!(a.data.kind, Kind::Density | Kind::Scalar)
            && matches!(b.data.kind, Kind::Potential | Kind::Scalar)
            && b.data.lattice.covers(a.data.lattice))
        .then_some((a, b))
    }

    /// Prefer named density and ESP fields if several pairs are available.
    pub fn mapping(&self, field: usize) -> Option<(usize, usize)> {
        if let Some(esp) = &self.computed
            && esp.owns(field)
        {
            return Some((esp.density, esp.potential));
        }
        let picked = self.fields.get(field)?.data.kind;
        if matches!(picked, Kind::Orbital | Kind::Gradient) {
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
                .filter(|&i| self.computed.as_ref().is_none_or(|esp| !esp.owns(i)))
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

    /// Attach computed or imported fields and show the incoming surface.
    pub fn attach(&mut self, incoming: Self) -> Result<(), &'static str> {
        let Some(mut computed) = incoming.computed else {
            if self.needs_esp_fields() {
                return Err("The ESP fields must be rebuilt before adding cube fields");
            }
            let first = incoming.fields.first().ok_or("The cube has no fields")?;
            let existing = |field: &Arc<Field>| {
                self.fields.iter().enumerate().position(|(i, current)| {
                    !self.computed.as_ref().is_some_and(|esp| esp.owns(i)) && current == field
                })
            };
            let selected = existing(first).unwrap_or(self.fields.len());
            let added = incoming
                .fields
                .into_iter()
                .filter(|field| existing(field).is_none())
                .collect();
            self.append(added)?;
            if self.placed.is_none_or(|p| p.field != selected) {
                self.placed = self.placement(selected);
                self.snapshot = None;
            }
            return Ok(());
        };

        // Give the pair its own slots so removing it preserves identical imports.
        let mut replacement = self.clone();
        replacement.remove_computed();
        if !replacement.fields.is_empty()
            && !Self::same_geometry(&self.geometry, &incoming.geometry)
        {
            return Err("The imported cube fields on this model use a different geometry");
        }
        replacement.geometry = incoming.geometry;
        let offset = replacement.fields.len();
        replacement.append(incoming.fields)?;
        computed.density += offset;
        computed.potential += offset;
        replacement.computed = Some(computed);
        replacement.placed = incoming.placed.map(|mut placed| {
            placed.field += offset;
            if let Some(esp) = &mut placed.esp {
                esp.field += offset;
            }
            placed
        });
        replacement.snapshot = None;
        *self = replacement;
        Ok(())
    }

    fn append(&mut self, fields: Vec<Arc<Field>>) -> Result<(), &'static str> {
        if self.fields.len() + fields.len() > MAX_FIELDS
            || self.sample_count() + fields.iter().map(|f| f.data.values.len()).sum::<usize>()
                > MAX_VALUES
        {
            return Err("The 3D model has reached its cube field limit");
        }
        self.fields.extend(fields);
        Ok(())
    }

    /// Delete the computed fields and their placements while keeping imported cubes.
    pub fn remove_computed(&mut self) {
        let Some(computed) = self.computed.take() else {
            return;
        };
        let remap = |field| {
            (!computed.owns(field)).then(|| {
                field
                    - usize::from(computed.density < field)
                    - usize::from(computed.potential < field)
            })
        };
        let placement = |mut placed: Placement| {
            placed.field = remap(placed.field)?;
            if let Some(esp) = &mut placed.esp {
                esp.field = remap(esp.field)?;
            }
            Some(placed)
        };
        self.placed = self.placed.and_then(placement);
        if self.placed.is_none() {
            self.snapshot = None;
        }
        self.panels.retain_mut(|panel| {
            let Some(placed) = placement(panel.placement) else {
                return false;
            };
            panel.placement = placed;
            true
        });
        if !self.fields.is_empty() {
            self.fields.remove(computed.density.max(computed.potential));
            self.fields.remove(computed.density.min(computed.potential));
        }
        if self.placed.is_none() {
            self.placed = self.placement(0);
        }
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

    // The desktop analysis figures use a single mesh. Sample the colour
    // field after simplification, just as for a rotating volume.
    pub fn analysis_mesh(
        field: Arc<Field>,
        iso: f32,
        color: Option<Arc<Field>>,
    ) -> Result<mesh::Mesh, String> {
        let build = Self {
            field,
            iso,
            esp: color,
        };
        let mut surface = mesh::simplify(&build.extract()?, 1800);
        if surface.triangles.is_empty() {
            return Err("No surface at this level. Try another isovalue or a finer grid.".into());
        }
        if let Some(color) = build.esp {
            surface.esp = Some(mesh::EspSamples {
                values: color.at_vertices(&surface)?,
                limit: 0.05,
            });
        }
        Ok(surface)
    }

    fn extract(&self) -> Result<mesh::Mesh, String> {
        if !self.iso.is_finite() || self.iso <= 0. {
            return Err("The cube isovalue must be finite and positive".into());
        }
        let lattice = self.field.data.lattice;
        if self
            .esp
            .as_ref()
            .is_some_and(|esp| !esp.data.lattice.covers(lattice))
        {
            return Err("The ESP grid does not cover the density grid".into());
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
        Ok(mesh)
    }

    pub fn meshes(self, atoms: usize) -> Result<Arc<[mesh::Mesh; 2]>, String> {
        let mesh = self.extract()?;
        let normal = mesh::simplify(&mesh, draw::DETAIL[0]);
        let turning = mesh::simplify(&normal, draw::turning_detail(atoms));
        let mut meshes = [normal, turning];
        if let Some(esp) = self.esp {
            let mut limit = None;
            for mesh in &mut meshes {
                let values = esp.at_vertices(mesh)?;
                let limit = *limit.get_or_insert_with(|| {
                    let peak = values.iter().map(|v| v.abs()).fold(0., f32::max);
                    if peak > 0. { peak } else { 0.001 }
                });
                mesh.esp = Some(mesh::EspSamples { values, limit });
            }
        }
        Ok(Arc::new(meshes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EspUnits {
    Atomic,
    KcalPerMol,
}

impl EspUnits {
    pub fn label(self) -> &'static str {
        match self {
            Self::Atomic => "a.u.",
            Self::KcalPerMol => "kcal/mol",
        }
    }

    pub fn amount(self, value: f32) -> String {
        match self {
            Self::Atomic if (0.001..1000.).contains(&value) => format!("{value:.3}"),
            Self::Atomic => format!("{value:.2e}"),
            Self::KcalPerMol => {
                let value = f64::from(value) * 627.509474;
                if (0.1..1000.).contains(&value) {
                    format!("{value:.1}")
                } else {
                    format!("{value:.2e}")
                }
            }
        }
    }
}

pub fn esp_labels(limit: f32, units: EspUnits) -> [String; 3] {
    let amount = units.amount(limit);
    [
        format!("−{amount}"),
        "0".into(),
        format!("+{amount} {}", units.label()),
    ]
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

mod samples_wire;

#[cfg(test)]
mod tests;
