//! Phase-aligned orbital surfaces and camera fit for path previews and movies.
use crate::{
    graphics::{EnergyProfileGeometry, PathOrbital as Orbital},
    models3d::surface::{Figure, Look, OrbitalRef, draw, mesh::Mesh, orbital},
    qcdata::{BasisSet, Frame, Spin, walsh::WalshDiagram},
};
use std::hash::{Hash, Hasher};

#[cfg(not(target_arch = "wasm32"))]
use std::{collections::HashMap, sync::Arc};

/// Sampling threads for one background mesh.
#[cfg(not(target_arch = "wasm32"))]
pub const BACKGROUND_THREADS: usize = 2;

/// A sample's phase-aligned AO row and basis. Light saves have neither.
pub fn row(diagram: &WalshDiagram, orbital: Orbital, sample: usize) -> Option<(&[f32], &BasisSet)> {
    let (row, basis) = match orbital {
        Orbital::Canonical(track) => {
            let point = diagram.point(diagram.tracks.get(track)?, sample)?;
            (point.coefficients, point.basis)
        }
        Orbital::Localized(rank) => {
            let point = diagram.ibo_point(rank, sample)?;
            (point.coefficients, point.basis)
        }
    };
    Some((row?, basis?))
}

/// One sample's mesh key: its phase-aligned row, geometry, basis and isovalue.
/// The registry is shared by every path, so two paths only share a mesh when
/// they would build the same one.
pub fn key(
    diagram: &WalshDiagram,
    orbital: Orbital,
    sample: usize,
    iso: f32,
    frame: &Frame,
) -> Option<String> {
    let (row, basis) = row(diagram, orbital, sample)?;
    let mut hash = std::hash::DefaultHasher::new();
    iso.to_bits().hash(&mut hash);
    for c in row {
        c.to_bits().hash(&mut hash);
    }
    // Saved paths keep coordinates as f32: hash what a reopened file has,
    // so a full save and reopen asks for the same mesh.
    let saved = |v: f64| (v as f32).to_bits();
    frame.numbers.hash(&mut hash);
    for xyz in &frame.positions_angstrom {
        xyz.map(saved).hash(&mut hash);
    }
    for shell in &basis.shells {
        (shell.atom, shell.l, shell.pure).hash(&mut hash);
        for value in shell.exponents_per_bohr2.iter().chain(&shell.coefficients) {
            saved(*value).hash(&mut hash);
        }
    }
    Some(format!("{}{:016x}", draw::PATH_ORBITAL, hash.finish()))
}

/// Use the registered mesh named by `key` with the requested surface settings.
pub fn figure(key: &str, (iso, look): (f32, Look)) -> Figure {
    Figure {
        orbital: OrbitalRef {
            result: key.into(),
            spin: Spin::Alpha,
            index: 0,
            localized: false,
        },
        iso,
        look,
        snapshot: None,
    }
}

/// Prepare the field at the same model coordinates used for drawing and meshing.
pub fn field(
    basis: &BasisSet,
    row: &[f64],
    points: &[[f32; 3]],
    workers: usize,
) -> Result<orbital::OrbitalField, String> {
    let centres: Vec<[f64; 3]> = points.iter().map(|p| p.map(f64::from)).collect();
    Ok(orbital::OrbitalField::new(basis, row, &centres)?.with_workers(workers))
}

/// Resolve the exact nearest sample on the export worker, including cold meshes.
/// Keep a separate cache for each path, orbital and isovalue. The keys are
/// sample indices, so successive frames can share the same mesh.
#[cfg(not(target_arch = "wasm32"))]
pub fn export_figure(
    path: &crate::qcdata::IrcPath,
    plot: &super::Plot,
    orbital: Orbital,
    frame: usize,
    appearance: (f32, Look),
    cache: &mut HashMap<usize, Arc<[Mesh; 2]>>,
) -> Result<(Figure, Arc<[Mesh; 2]>), String> {
    let coordinate = *path
        .orbital_coordinates()
        .get(frame)
        .ok_or("Missing orbital frame.")?;
    let i = crate::graphics::path_animation::nearest_sample(&plot.diagram, coordinate, |_| true)
        .unwrap_or(0);
    if let Some(meshes) = cache.get(&i) {
        return Ok((figure(draw::EXPORT_ORBITAL, appearance), meshes.clone()));
    }
    let sample = plot
        .diagram
        .frames
        .get(i)
        .and_then(|s| path.orbital_frame(s.path_index))
        .ok_or("Missing orbital sample.")?;
    let key = key(&plot.diagram, orbital, i, appearance.0, &sample)
        .ok_or("Missing orbital coefficients.")?;
    let meshes = if let Some(meshes) = draw::path_registered(&key) {
        meshes
    } else {
        let (coefficients, basis) =
            row(&plot.diagram, orbital, i).ok_or("Missing orbital coefficients.")?;
        let coefficients = coefficients
            .iter()
            .copied()
            .map(f64::from)
            .collect::<Vec<_>>();
        let points = sample
            .positions_angstrom
            .iter()
            .map(|p| p.map(|v| v as f32))
            .collect::<Vec<_>>();
        let field = field(basis, &coefficients, &points, BACKGROUND_THREADS)?;
        // Export frames always use the full-detail slot, even on a turntable.
        let mesh = orbital::export_mesh(&field, &points, appearance.0)
            .ok_or("The surface reaches past the grid at this isovalue; raise it")?;
        Arc::new([mesh, Default::default()])
    };
    cache.insert(i, meshes.clone());
    Ok((figure(draw::EXPORT_ORBITAL, appearance), meshes))
}

/// Match the 3D view's heavy-atom center, including the all-hydrogen fallback.
pub fn orbital_reach(geometry: &EnergyProfileGeometry, meshes: &[Mesh; 2]) -> Result<f32, String> {
    let numbers = &geometry.frame.numbers;
    let positions = &geometry.frame.positions_angstrom;
    if numbers.len() != positions.len() || positions.is_empty() {
        return Err("Invalid orbital-path geometry.".into());
    }
    let heavy = numbers.iter().any(|&number| number != 1);
    let count = numbers
        .iter()
        .filter(|&&number| !heavy || number != 1)
        .count() as f32;
    let center = numbers
        .iter()
        .zip(positions)
        .filter(|(number, _)| !heavy || **number != 1)
        .fold([0.; 3], |[cx, cy, cz], (_, point)| {
            let [x, y, z] = point.map(|v| v as f32 / count);
            [cx + x, cy + y, cz + z]
        });
    meshes
        .iter()
        .flat_map(|mesh| &mesh.positions)
        .try_fold(0_f32, |reach, point| {
            let distance = point
                .iter()
                .zip(center)
                .map(|(&a, b)| (a - b).powi(2))
                .sum::<f32>()
                .sqrt();
            if distance.is_finite() {
                Ok(reach.max(distance))
            } else {
                Err("The orbital surface has invalid coordinates.".into())
            }
        })
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn canonical_and_localized_panels_reuse_the_nearest_full_detail_sample() {
    let doc = crate::document::Document::from_native_file(include_bytes!(
        "../../crates/io/tests/fixtures/orbital-scene/claisen-path.rsk"
    ))
    .unwrap();
    let search = super::saved_search(&doc.science.results[0].result).unwrap();
    let path = search.irc.as_ref().unwrap();
    let plot = super::Plot::new(path).unwrap();
    let homo = plot.track_at(plot.ts, plot.homo(plot.ts).unwrap()).unwrap();
    let appearance = (0.05, Look::default());
    // The first two IRC frames both use the sample at frame 0.
    for orbital in [Orbital::Canonical(homo), Orbital::Localized(0)] {
        let mut cache = HashMap::new();
        let (shown, meshes) =
            export_figure(path, &plot, orbital, 0, appearance, &mut cache).unwrap();
        assert_eq!((shown.iso, shown.look), appearance);
        assert_eq!(shown.orbital.result, draw::EXPORT_ORBITAL);
        assert!(!meshes[0].triangles.is_empty());
        let (_, next) = export_figure(path, &plot, orbital, 1, appearance, &mut cache).unwrap();
        assert!(Arc::ptr_eq(&meshes, &next));
        assert_eq!(cache.into_keys().collect::<Vec<_>>(), [0]);
    }
}
