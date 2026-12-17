//! Build one signed molecular orbital on Studio's native background worker.

use crate::app::xtb::orbitals::{Meshes, PRESETS};
use reshiki::models3d::surface::orbital::{OrbitalField, orbital_meshes_cancellable};
use reshiki::qcdata::{Orbitals, Spin};
use reshiki_xtb_worker::client::Cancel;
use std::sync::Arc;

/// Use the calculation's atom order and unrotated world coordinates in Å.
/// The level is zero-based within its spin channel.
pub(in super::super) fn build(
    orbitals: &Orbitals,
    spin: Spin,
    level: usize,
    positions_angstrom: &[[f64; 3]],
    iso: f32,
    cancel: &Cancel,
) -> Result<Meshes, String> {
    if cancel.is_cancelled() {
        return Err("Canceled".into());
    }
    let (basis, row) = orbitals
        .row(spin, level)
        .ok_or("The calculation did not return coefficients for this orbital.")?;
    // Match the path viewer's two-thread background sampling budget.
    let field = OrbitalField::new(basis, row, positions_angstrom)?.with_workers(2);
    let points: Vec<_> = positions_angstrom
        .iter()
        .map(|p| p.map(|x| x as f32))
        .collect();
    let meshes = orbital_meshes_cancellable(&field, &points, iso, &|| cancel.is_cancelled());
    if cancel.is_cancelled() {
        return Err("Canceled".into());
    }
    let meshes = meshes.ok_or("The orbital extends beyond the sampling grid.")?;
    if meshes[0].triangles.is_empty() {
        let next = if PRESETS.into_iter().any(|preset| preset < iso) {
            "Try a lower isovalue or another level."
        } else {
            "Try another level."
        };
        return Err(format!("No surface at ±{iso:.2}. {next}"));
    }
    Ok(Meshes(Arc::new(meshes)))
}

#[test]
fn studio_orbital_field_keeps_the_selected_beta_row_and_both_phases_in_world_space() {
    use crate::app::xtb::orbitals::ISO;
    use reshiki::qcdata::{BasisSet, Beta, OrbitalSet, Shell};

    // Only the second beta level has a stored row, a p_z orbital.
    let spectrum = OrbitalSet {
        energies_hartree: vec![-0.5, 0.1],
        occupations: vec![1., 0.],
        symmetries: vec![],
        rows: vec![],
        coefficients: vec![],
    };
    let orbitals = Orbitals {
        basis: Some(BasisSet {
            shells: vec![Shell {
                atom: 0,
                l: 1,
                pure: false,
                exponents_per_bohr2: vec![0.6],
                coefficients: vec![1.],
            }],
        }),
        core_electrons: vec![],
        alpha: spectrum.clone(),
        beta: Beta::Unrestricted(OrbitalSet {
            rows: vec![1],
            coefficients: vec![0., 0., 1.],
            ..spectrum
        }),
    };
    let points = [[5., -3., 2.5]];
    let cancel = Cancel::default();
    assert!(build(&orbitals, Spin::Alpha, 1, &points, ISO, &cancel).is_err());
    let meshes = build(&orbitals, Spin::Beta, 1, &points, ISO, &cancel).unwrap();
    let [rest, turn] = &*meshes.0;
    assert!(turn.triangles.len() <= rest.triangles.len());
    for mesh in [rest, turn] {
        assert!(mesh.positive.contains(&true) && mesh.positive.contains(&false));
        for (face, &positive) in mesh.triangles.iter().zip(&mesh.positive) {
            for &i in face {
                let [_, _, z] = mesh.positions[i as usize];
                assert_eq!(z > 2.5, positive);
            }
        }
    }
    cancel.cancel();
    assert_eq!(
        build(&orbitals, Spin::Beta, 1, &points, ISO, &cancel).unwrap_err(),
        "Canceled"
    );
}
