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
            surface_iso: None,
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
        limit: Some(1.),
    });
    volume.placed = Some(placement);
    let build = volume.build().unwrap();
    let key = draw::volume_key(&build);
    let meshes = build.meshes(1).unwrap();
    assert!(!meshes[0].triangles.is_empty());
    for mesh in meshes.iter() {
        let samples = mesh.esp.as_ref().unwrap();
        assert_eq!(samples.values.len(), mesh.positions.len());
        assert!(samples.values.iter().any(|v| *v > 0.));
        assert!(samples.values.iter().any(|v| *v < 0.));
        assert_eq!(samples.limit, meshes[0].esp.as_ref().unwrap().limit);
        for (&[x, y, z], &value) in mesh.positions.iter().zip(&samples.values) {
            assert!(
                (value - (x + 2. * y - z)).abs() < 1e-6,
                "{value} at {x}, {y}, {z}"
            );
        }
    }
    let samples = meshes[0].esp.as_ref().unwrap();
    assert_eq!(
        samples.limit,
        samples.values.iter().map(|v| v.abs()).fold(0., f32::max)
    );
    volume.placed.as_mut().unwrap().esp.as_mut().unwrap().limit = Some(0.2);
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

#[test]
fn cube_samples_use_a_compact_exact_little_endian_wire_format() {
    let grid = Lattice {
        origin: [0.; 3],
        axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        size: [2; 3],
    };
    let field = field("Data", Kind::Scalar, grid, |[x, y, z]| {
        (x + 2. * y - z) as f32
    });
    let wire = serde_json::to_value(&field).unwrap();
    let expected = "AAAAAAAAgD8AAABAAABAQAAAgL8AAAAAAACAPwAAAEA=";
    assert_eq!(wire["values"], expected);
    let restored: Field = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(*field, restored);
    let mut legacy = wire.clone();
    legacy["values"] = serde_json::json!(field.data().values);
    assert_eq!(serde_json::from_value::<Field>(legacy).unwrap(), restored);
    let mut short = wire;
    short["values"] = serde_json::json!("AAAAAA==");
    assert!(serde_json::from_value::<Field>(short).is_err());
}

#[test]
fn coarser_esp_lattice_covers_a_finer_density_lattice() {
    let density = Lattice {
        origin: [-2.; 3],
        axes: [[0.25, 0., 0.], [0., 0.25, 0.], [0., 0., 0.25]],
        size: [17; 3],
    };
    let esp = Lattice {
        axes: density.axes.map(|axis| axis.map(|step| 2. * step)),
        size: [9; 3],
        ..density
    };
    let volume = volume(vec![
        field("Density", Kind::Density, density, |p| {
            (1. - p.iter().map(|v| v * v).sum::<f64>()).max(0.) as f32
        }),
        field("ESP", Kind::Potential, esp, |[x, _, _]| x as f32),
    ]);
    assert_eq!(volume.mapping(0), Some((0, 1)));
    assert_eq!(volume.placement(0).unwrap().iso, 0.001);
}

#[test]
fn import_reduction_preserves_density_and_esp_pairing() {
    let imported = |label, kind, n: usize| {
        let step = 16. / (n - 1) as f64;
        let grid = Lattice {
            origin: [-8.; 3],
            axes: [[step, 0., 0.], [0., step, 0.], [0., 0., step]],
            size: [n; 3],
        };
        let reduced = grid.for_import(MAX_VALUES).unwrap();
        assert!(reduced.size.into_iter().all(|size| size < n));
        field(label, kind, reduced, |_| 1.)
    };
    let volume = volume(vec![
        imported("Density", Kind::Density, 161),
        imported("ESP", Kind::Potential, 160),
    ]);
    assert_eq!(volume.mapping(0), Some((0, 1)));
}

#[test]
fn import_keeps_a_lattice_within_budget() {
    let grid = Lattice {
        origin: [-2., -1., 3.],
        axes: [[0.25, 0.05, 0.], [0., 0.22, 0.], [0.01, 0., 0.2]],
        size: [3, 4, 5],
    };
    assert_eq!(grid.for_import(3 * 4 * 5), Some(grid));
}

#[test]
fn density_integrates_to_the_occupied_electron_count_and_esp_covers_the_mesh() {
    use reshiki_qcdata::{
        ANGSTROM_PER_BOHR, BasisSet, Beta, OrbitalSet, Orbitals, Shell, esp::Potential,
    };
    use std::sync::atomic::AtomicBool;

    let mut frame = (*volume(Vec::new()).geometry).clone();
    frame.numbers = vec![4];
    frame.positions_angstrom = vec![[0.013, -0.05, 0.12]];
    let orbitals = Orbitals {
        basis: Some(BasisSet {
            shells: (0..=1)
                .map(|l| Shell {
                    atom: 0,
                    l,
                    pure: false,
                    exponents_per_bohr2: vec![0.8, 2.],
                    coefficients: vec![1., 0.3],
                })
                .collect(),
        }),
        core_electrons: vec![],
        alpha: OrbitalSet {
            energies_hartree: vec![-1., -0.5],
            occupations: vec![2., 2.],
            symmetries: vec![],
            rows: vec![0, 1],
            coefficients: vec![1., 0., 0., 0., 0., 0.6, 0.8, 0.],
        },
        beta: Beta::Restricted,
    };
    let canceled = AtomicBool::new(false);
    let iso = 0.001;
    let step = 0.17;
    let sample = |max| {
        super::super::density_volume(&frame, &orbitals, iso, step, max, 2, &canceled).unwrap()
    };
    assert!(sample(27).is_none());
    let (lattice, density) = sample(200_000).unwrap();
    let electrons = density.iter().copied().map(f64::from).sum::<f64>()
        * (f64::from(step) / ANGSTROM_PER_BOHR).powi(3);
    assert!(
        (electrons - 4.).abs() < 0.04,
        "density integrates to {electrons}"
    );

    let potential = Potential::new(&frame, &orbitals, &canceled).unwrap();
    let (fields, placed) = surface_esp(lattice, density, iso, &potential, 2, &canceled).unwrap();
    let mut volume = volume(Vec::from(fields));
    volume.geometry = Arc::new(frame);
    volume.placed = Some(placed);
    let volume: Volume = serde_json::from_slice(&serde_json::to_vec(&volume).unwrap()).unwrap();
    volume.validate().unwrap();
    let [density, esp] = &volume.fields[..] else {
        panic!("expected two fields")
    };
    let missing = |v: f32| v.to_bits() == (-0.0_f32).to_bits();
    assert!(esp.data.values.iter().copied().any(missing));

    let size = lattice.size;
    let grid = mesh::Grid {
        origin: [0.; 3],
        step: 1.,
        size,
    };
    let raw = mesh::isosurface_lattice(grid, iso, &density.data.values).unwrap();
    let allows = |p| esp.surface_cell(p).is_some();
    let reduced = mesh::simplify_where(&raw, 200, allows);
    assert!(reduced.triangles.len() < raw.triangles.len());
    let offsets = mesh::lattice_offsets(size);
    for mesh in [&raw, &reduced] {
        assert!(!mesh.positions.is_empty());
        for &point in &mesh.positions {
            let [(x, _), (y, _), (z, _)] = esp
                .surface_cell(point)
                .expect("covered interpolation stencil");
            let base = x + size[0] * (y + size[1] * z);
            assert!(offsets.iter().all(|d| !missing(esp.data.values[base + d])));
        }
    }

    let full_points: Vec<_> = (0..density.data.values.len())
        .map(|i| {
            lattice
                .point(
                    [i % size[0], i / size[0] % size[1], i / (size[0] * size[1])].map(|n| n as f64),
                )
                .map(|v| v / ANGSTROM_PER_BOHR)
        })
        .collect();
    let dense = Field::try_from(FieldData {
        values: potential
            .values(&full_points, 2, &canceled)
            .unwrap()
            .into_iter()
            .map(|v| v as f32)
            .collect(),
        surface_iso: None,
        ..esp.data.clone()
    })
    .unwrap();
    for (&value, &full) in esp.data.values.iter().zip(&dense.data.values) {
        assert!(missing(value) || value == full);
    }
    let meshes = volume.build().unwrap().meshes(1).unwrap();
    let samples = meshes[0].esp.as_ref().unwrap();
    assert_eq!(
        samples.limit,
        samples.values.iter().map(|v| v.abs()).fold(0., f32::max)
    );
    for mesh in meshes.iter() {
        for (&p, &v) in mesh
            .positions
            .iter()
            .zip(&mesh.esp.as_ref().unwrap().values)
        {
            let grid =
                std::array::from_fn(|i| (f64::from(p[i]) - lattice.origin[i]) / f64::from(step));
            assert!((dense.sample(grid) - v).abs() < 1e-7);
        }
    }
}
