//! Build isosurface meshes from orbital coefficient rows.
use reshiki::models3d::surface::orbital;
use reshiki::path_orbitals::export::field;
use reshiki::qcdata::{self, BasisSet};
use std::sync::Arc;

/// The coefficient row of orbital `index` of `spin`, if `orbitals` keeps it.
pub(crate) fn row(
    orbitals: &qcdata::Orbitals,
    spin: qcdata::Spin,
    index: usize,
) -> Option<(&BasisSet, &[f64])> {
    orbitals.row(spin, index)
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
