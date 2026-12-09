//! Electrostatic potential on the interpolation cells of a density surface.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use reshiki_qcdata::{ANGSTROM_PER_BOHR, esp::Potential};

use super::{Esp, Field, FieldData, Kind, Lattice, Look, Placement, mesh};

/// A density field, its ESP field, and a placement for this isovalue.
/// The placement indexes the returned fields in order.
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
        surface_iso: None,
        values: density,
    })?;
    let data = &density.data().values;
    let [nx, ny, nz] = lattice.size;
    let offsets = mesh::lattice_offsets(lattice.size);
    let inside: Vec<_> = data
        .iter()
        .map(|&v| mesh::level_sample(v, iso) > iso)
        .collect();
    let mut needed = vec![false; data.len()];
    for z in 0..nz - 1 {
        if canceled.load(Ordering::Relaxed) {
            return Err("ESP calculation canceled".into());
        }
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                let base = x + nx * (y + ny * z);
                if offsets[1..]
                    .iter()
                    .any(|&d| inside[base + d] != inside[base])
                {
                    for d in offsets {
                        needed[base + d] = true;
                    }
                }
            }
        }
    }
    let points: Vec<_> = needed
        .iter()
        .enumerate()
        .filter(|&(_, &keep)| keep)
        .map(|(i, _)| {
            lattice
                .point([i % nx, i / nx % ny, i / (nx * ny)].map(|n| n as f64))
                .map(|v| v / ANGSTROM_PER_BOHR)
        })
        .collect();
    let computed = potential
        .values(&points, workers, canceled)
        .map_err(|e| e.to_string())?;
    // The wire codec preserves negative zero, and computed zero is positive zero.
    let mut values = vec![-0.; data.len()];
    let nodes = values
        .iter_mut()
        .zip(needed)
        .filter_map(|(node, keep)| keep.then_some(node));
    for (node, value) in nodes.zip(computed) {
        *node = value as f32 + 0.;
    }
    let esp = Field::try_from(FieldData {
        label: "Electrostatic potential".into(),
        kind: Kind::Potential,
        lattice,
        surface_iso: Some(iso),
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
