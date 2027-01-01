//! Electrostatic potential sampled on a lattice for a density surface.

use std::sync::{Arc, atomic::AtomicBool};

use reshiki_qcdata::{
    ANGSTROM_PER_BOHR, Frame, Orbitals,
    esp::{Potential, worker_count},
};

use super::{ComputedEsp, Esp, Field, FieldData, Kind, Lattice, Look, Placement};

const MAX_DENSITY_SAMPLES: usize = 1_000_000;
pub(super) const DENSITY_LABEL: &str = "Electron density";
pub(super) const POTENTIAL_LABEL: &str = "Electrostatic potential";
type SampledEsp = ([Arc<Field>; 2], Placement);

impl ComputedEsp {
    /// Sample this recipe, or return no fields if the density grid exceeds its cap.
    pub fn sample(
        &self,
        frame: &Frame,
        orbitals: &Orbitals,
        canceled: &AtomicBool,
        progress: &(dyn Fn(u8) + Sync),
    ) -> Result<Option<SampledEsp>, String> {
        let workers = worker_count(usize::MAX).saturating_sub(1).max(1);
        let Some((lattice, density)) = super::super::density_volume(
            frame,
            orbitals,
            self.iso,
            self.step,
            MAX_DENSITY_SAMPLES,
            workers,
            canceled,
        )?
        else {
            return Ok(None);
        };
        progress(0);
        let potential =
            Potential::new(frame, orbitals, canceled).map_err(|error| error.to_string())?;
        surface_esp(
            lattice, density, self.iso, &potential, workers, canceled, progress,
        )
        .map(Some)
    }
}

// About this many ESP points. Smaller boxes use the density step: a 2× step reached
// 4.5% interpolation error on butadiene (100k nodes). Larger ones scale the step so
// caffeine (210k nodes) takes seconds, not 16 s, on eight cores.
const ESP_POINTS: f64 = 100_000.;
// Leave isovalue-slider room down to half the placed value.
const DENSITY_CROP_LEVEL: f32 = 0.5;

/// A cropped density field, its ESP field, and a placement for this isovalue.
/// The placement indexes the returned fields in order.
/// The progress callback reports the percentage of sampled ESP points.
/// A node exactly on a charged nucleus yields positive infinity, which the field rejects.
pub fn surface_esp(
    lattice: Lattice,
    density: Vec<f32>,
    iso: f32,
    potential: &Potential,
    workers: usize,
    canceled: &AtomicBool,
    progress: &(dyn Fn(u8) + Sync),
) -> Result<SampledEsp, String> {
    if !iso.is_finite() || iso <= 0. {
        return Err("The density isovalue must be finite and positive".into());
    }
    let (lattice, density) = crop_density(lattice, density, iso * DENSITY_CROP_LEVEL)?;
    let density = Field::try_from(FieldData {
        label: DENSITY_LABEL.into(),
        kind: Kind::Density,
        lattice,
        values: density,
    })?;
    let nodes = lattice.size.iter().product::<usize>() as f64;
    let factor = (nodes / ESP_POINTS).cbrt().max(1.);
    let intervals = lattice.size.map(|n| (n - 1) as f64);
    let size = intervals.map(|n| (n / factor).ceil() as usize + 1);
    // Round the interval count up and fit the step to the original bounds.
    let esp_lattice = Lattice {
        size,
        axes: std::array::from_fn(|i| {
            let scale = intervals[i] / (size[i] - 1) as f64;
            lattice.axes[i].map(|step| step * scale)
        }),
        ..lattice
    };
    let count = esp_lattice
        .sample_count()
        .ok_or("The ESP field has an invalid voxel grid")?;
    let [nx, ny, _] = size;
    let points: Vec<_> = (0..count)
        .map(|i| {
            esp_lattice
                .point([i % nx, i / nx % ny, i / (nx * ny)].map(|n| n as f64))
                .map(|v| v / ANGSTROM_PER_BOHR)
        })
        .collect();
    let values = potential
        .values(&points, workers, canceled, progress)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|v| v as f32)
        .collect();
    let esp = Field::try_from(FieldData {
        label: POTENTIAL_LABEL.into(),
        kind: Kind::Potential,
        lattice: esp_lattice,
        values,
    })?;
    let placed = Placement {
        field: 0,
        iso,
        look: Look {
            fill: super::super::Fill::Solid,
            mesh: false,
            opacity: 100,
            phase_colors: None,
        },
        esp: Some(Esp {
            field: 1,
            limit: None,
        }),
    };
    Ok(([Arc::new(density), Arc::new(esp)], placed))
}

/// The density on the smallest sub-lattice holding every node at or above `cutoff`,
/// plus one node on each side where the lattice has one.
pub fn crop_density(
    lattice: Lattice,
    density: Vec<f32>,
    cutoff: f32,
) -> Result<(Lattice, Vec<f32>), &'static str> {
    if lattice.sample_count() != Some(density.len()) {
        return Err("The density grid has an invalid size or sample count");
    }
    let [nx, ny, _] = lattice.size;
    let mut lower = lattice.size;
    let mut upper = [0; 3];
    for (i, &value) in density.iter().enumerate() {
        if value >= cutoff {
            let node = [i % nx, i / nx % ny, i / (nx * ny)];
            for axis in 0..3 {
                lower[axis] = lower[axis].min(node[axis].saturating_sub(1));
                upper[axis] = upper[axis].max((node[axis] + 1).min(lattice.size[axis] - 1));
            }
        }
    }
    if lower == lattice.size {
        return Err("The density never reaches this isovalue");
    }
    let size = std::array::from_fn(|i| upper[i] - lower[i] + 1);
    if size == lattice.size {
        return Ok((lattice, density));
    }
    let mut cropped = Vec::with_capacity(size.iter().product());
    for z in lower[2]..=upper[2] {
        for y in lower[1]..=upper[1] {
            let start = lower[0] + nx * (y + ny * z);
            cropped.extend_from_slice(&density[start..start + size[0]]);
        }
    }
    let lattice = Lattice {
        origin: lattice.point(lower.map(|n| n as f64)),
        size,
        ..lattice
    };
    Ok((lattice, cropped))
}
