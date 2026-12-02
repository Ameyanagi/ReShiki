use super::*;
use std::time::Instant;

fn field(label: &str, kind: Kind, lattice: Lattice, f: impl Fn([f64; 3]) -> f32) -> Arc<Field> {
    let [nx, ny, nz] = lattice.size;
    let values = (0..nx * ny * nz)
        .map(|i| {
            f(lattice.point([
                (i % nx) as f64,
                (i / nx % ny) as f64,
                (i / (nx * ny)) as f64,
            ]))
        })
        .collect();
    Arc::new(
        Field::try_from(FieldData {
            label: label.into(),
            kind,
            lattice,
            values,
        })
        .unwrap(),
    )
}

fn volume(fields: Vec<Arc<Field>>) -> Volume {
    Volume {
        geometry: Arc::new(Frame {
            numbers: vec![6],
            positions_angstrom: vec![[0.; 3]],
            isotopes: vec![],
            masses_amu: vec![],
            charge: 0,
            multiplicity: 1,
            drawing_atoms: vec![],
        }),
        fields,
        placed: None,
        snapshot: None,
        panels: vec![],
    }
}

#[test]
fn esp_interpolates_on_a_skew_grid_and_range_keeps_the_mesh_key() {
    let grid = Lattice {
        origin: [-2., -2., -2.],
        axes: [[0.25, 0.05, 0.], [0., 0.22, 0.], [0.01, 0., 0.2]],
        size: [17; 3],
    };
    let mut volume = volume(vec![
        field("Density", Kind::Density, grid, |p| {
            (1. - p.into_iter().map(|v| v * v).sum::<f64>()) as f32
        }),
        field("ESP", Kind::Potential, grid, |[x, y, z]| {
            (x + 2. * y - z) as f32
        }),
    ]);
    assert_eq!(volume.mapping(1), Some((0, 1)));
    let mut placement = volume.placement(0).unwrap();
    placement.iso = 0.5;
    placement.esp = Some(Esp {
        field: 1,
        limit: 1.,
    });
    volume.placed = Some(placement);
    let build = volume.build().unwrap();
    let key = draw::volume_key(&build);
    let meshes = build.meshes(1).unwrap();
    assert!(!meshes[0].triangles.is_empty());
    for mesh in meshes.iter() {
        assert_eq!(mesh.esp.len(), mesh.positions.len());
        assert!(mesh.esp.iter().any(|v| *v > 0.));
        assert!(mesh.esp.iter().any(|v| *v < 0.));
        for (&[x, y, z], &value) in mesh.positions.iter().zip(&mesh.esp) {
            assert!(
                (value - (x + 2. * y - z)).abs() < 1e-6,
                "{value} at {x}, {y}, {z}"
            );
        }
    }
    volume.placed.as_mut().unwrap().esp.as_mut().unwrap().limit = 0.2;
    assert_eq!(key, draw::volume_key(&volume.build().unwrap()));
    assert_eq!(esp_color(0.5), [230; 3]);
    assert!(esp_color(0.)[0] > esp_color(0.)[2]);
    assert!(esp_color(1.)[2] > esp_color(1.)[0]);

    let wire = serde_json::to_vec(&volume).unwrap();
    let reopened: Volume = serde_json::from_slice(&wire).unwrap();
    assert_eq!(reopened, volume);
    let shifted = Lattice {
        origin: [-2.01, -2., -2.],
        ..grid
    };
    assert!(!grid.matches(shifted));
}

#[test]
fn reference_80_cubed_mesh_is_built_on_a_worker_and_cached() {
    let grid = Lattice {
        origin: [-4.; 3],
        axes: [[0.10, 0., 0.], [0., 0.10, 0.], [0., 0., 0.10]],
        size: [80; 3],
    };
    let mut volume = volume(vec![field("Orbital", Kind::Orbital, grid, |[x, y, z]| {
        (x * (-2. * (x * x + y * y + z * z)).exp()) as f32
    })]);
    volume.placed = volume.placement(0);
    let build = volume.build().unwrap();
    let key = draw::volume_key(&build);
    let build_time = Instant::now();
    let meshes = std::thread::spawn(move || build.meshes(1).unwrap())
        .join()
        .unwrap();
    let elapsed = build_time.elapsed();
    assert!(meshes[0].positive.contains(&true));
    assert!(meshes[0].positive.contains(&false));
    assert!(!meshes[0].triangles.is_empty());
    draw::register(key, meshes.clone());
    let cached_time = Instant::now();
    let cached = draw::registered(key).unwrap();
    let lookup = cached_time.elapsed();
    assert!(Arc::ptr_eq(&cached, &meshes));
    eprintln!(
        "80³ cube (signed orbital): mesh build {elapsed:?}, cache lookup {lookup:?}, {} drawing / {} turning triangles",
        meshes[0].triangles.len(),
        meshes[1].triangles.len()
    );
}
