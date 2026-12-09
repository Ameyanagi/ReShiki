//! Electrostatic potential sampled on a lattice for a density surface.

use std::sync::{Arc, atomic::AtomicBool};

use reshiki_qcdata::{ANGSTROM_PER_BOHR, esp::Potential};

use super::{Esp, Field, FieldData, Kind, Lattice, Look, Placement};

// Coarser grids exceeded 2% interpolation error on the GFN2 butadiene surface.
const ESP_STEP_FACTOR: f64 = 1.;

/// A density field, its ESP field, and a placement for this isovalue.
/// The placement indexes the returned fields in order.
/// A node exactly on a charged nucleus yields positive infinity, which the field rejects.
pub fn surface_esp(
    lattice: Lattice,
    density: Vec<f32>,
    iso: f32,
    potential: &Potential,
    workers: usize,
    canceled: &AtomicBool,
) -> Result<([Arc<Field>; 2], Placement), String> {
    if !iso.is_finite() || iso <= 0. {
        return Err("The density isovalue must be finite and positive".into());
    }
    let density = Field::try_from(FieldData {
        label: "Electron density".into(),
        kind: Kind::Density,
        lattice,
        values: density,
    })?;
    let intervals = lattice.size.map(|n| (n - 1) as f64);
    let size = intervals.map(|n| (n / ESP_STEP_FACTOR).ceil() as usize + 1);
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
        .values(&points, workers, canceled)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|v| v as f32)
        .collect();
    let esp = Field::try_from(FieldData {
        label: "Electrostatic potential".into(),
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
        },
        esp: Some(Esp {
            field: 1,
            limit: None,
        }),
    };
    Ok(([Arc::new(density), Arc::new(esp)], placed))
}
