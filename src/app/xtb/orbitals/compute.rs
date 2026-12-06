//! Build isosurface meshes from orbital coefficient rows.
use reshiki::models3d::surface::orbital;
use reshiki::qcdata::{self, BasisSet};
use std::sync::Arc;

/// The coefficient row of orbital `index` of `spin`, if `orbitals` keeps it.
pub(crate) fn row(
    orbitals: &qcdata::Orbitals,
    spin: qcdata::Spin,
    index: usize,
) -> Option<(&BasisSet, &[f64])> {
    let basis = orbitals.basis.as_ref()?;
    let set = match (&orbitals.beta, spin) {
        (qcdata::Beta::Unrestricted(beta), qcdata::Spin::Beta) => beta,
        _ => &orbitals.alpha,
    };
    let at = set.rows.binary_search(&u32::try_from(index).ok()?).ok()?;
    let n = basis
        .shells
        .iter()
        .map(qcdata::Shell::n_functions)
        .sum::<usize>();
    Some((basis, set.coefficients.get(at * n..(at + 1) * n)?))
}

/// The isosurface meshes of one orbital around the model's `points` (Å),
/// or why there are none.
pub(in crate::app::xtb) fn meshes(
    basis: &BasisSet,
    row: &[f64],
    points: &[[f32; 3]],
    iso: f32,
) -> Result<super::Meshes, String> {
    meshes_on(basis, row, points, iso, usize::MAX)
}

/// [`meshes`] on at most `workers` sampling threads.
pub(in crate::app::xtb) fn meshes_on(
    basis: &BasisSet,
    row: &[f64],
    points: &[[f32; 3]],
    iso: f32,
    workers: usize,
) -> Result<super::Meshes, String> {
    let field = field(basis, row, points, workers)?;
    orbital::orbital_meshes(&field, points, iso)
        .map(|meshes| super::Meshes(Arc::new(meshes)))
        .ok_or_else(|| "The surface reaches past the grid at this isovalue; raise it".into())
}

#[cfg(not(target_arch = "wasm32"))]
pub(in crate::app::xtb) fn export_mesh(
    basis: &BasisSet,
    row: &[f64],
    points: &[[f32; 3]],
    iso: f32,
    workers: usize,
) -> Result<Arc<[reshiki::models3d::surface::mesh::Mesh; 2]>, String> {
    let field = field(basis, row, points, workers)?;
    // Export frames always use the full-detail slot, even on a turntable.
    orbital::export_mesh(&field, points, iso)
        .map(|mesh| Arc::new([mesh, Default::default()]))
        .ok_or_else(|| "The surface reaches past the grid at this isovalue; raise it".into())
}

fn field(
    basis: &BasisSet,
    row: &[f64],
    points: &[[f32; 3]],
    workers: usize,
) -> Result<orbital::OrbitalField, String> {
    let centres: Vec<[f64; 3]> = points.iter().map(|p| p.map(f64::from)).collect();
    Ok(orbital::OrbitalField::new(basis, row, &centres)?.with_workers(workers))
}
