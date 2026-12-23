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
        computed: None,
    }
}

#[test]
fn removing_computed_esp_keeps_imported_fields_and_remaps_their_panels() {
    let grid = Lattice {
        origin: [0.; 3],
        axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        size: [2; 3],
    };
    let density = field("Density", Kind::Density, grid, |p| p[0] as f32);
    let potential = field("Potential", Kind::Potential, grid, |p| p[1] as f32);
    let mut computed = volume(vec![density.clone(), potential.clone()]);
    computed.computed = Some(ComputedEsp {
        result: "0123456789abcdef".into(),
        iso: 0.001,
        step: 0.13,
        density: 0,
        potential: 1,
    });
    computed.placed = computed.placement(0);
    let mut merged = volume(vec![density.clone()]);
    merged.attach(computed).unwrap();
    let placed = merged.placed.unwrap();
    let esp = placed.esp.unwrap();
    assert_eq!((placed.field, esp.field), (1, 2));
    assert_eq!(merged.esp_units(esp), EspUnits::KcalPerMol);
    merged.panels.push(Panel {
        placement: placed,
        snapshot: None,
    });

    merged.attach(volume(vec![potential.clone()])).unwrap();
    assert_eq!(merged.placed.unwrap().field, 3);
    let mut imported = merged.placement(0).unwrap();
    imported.esp = Some(Esp {
        field: 3,
        limit: None,
    });
    merged.panels.push(Panel {
        placement: imported,
        snapshot: None,
    });
    merged.remove_computed();
    merged.validate().unwrap();
    assert_eq!(merged.fields, vec![density, potential]);
    assert_eq!(merged.placed.unwrap().field, 1);
    assert_eq!(merged.panels.len(), 1);
    let esp = merged.panels[0].placement.esp.unwrap();
    assert_eq!(esp.field, 1);
    assert_eq!(merged.esp_units(esp), EspUnits::Atomic);
}

#[test]
fn esp_sampling_clamps_faces_and_uses_each_available_axis_order() {
    let grid = Lattice {
        origin: [0.; 3],
        axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        size: [2, 3, 6],
    };
    let potential = |[x, y, z]: [f64; 3]| ((1. + x) * y * y + z * z * z - 2. * z) as f32;
    let esp = field("ESP", Kind::Potential, grid, potential);
    for point in [
        [0.5_f64, 1.25, 0.25],
        [0.25, 0.75, 2.5],
        [0.75, 1.5, 4.75],
        [-0.1, 0.5, 5.1],
        [1.1, 2.1, -0.1],
    ] {
        let [x, y, z] = point;
        let expected = potential([x.clamp(0., 1.), y.clamp(0., 2.), z.clamp(0., 5.)]);
        assert_eq!(esp.sample(point), expected, "{point:?}");
    }
    for z in 0..6 {
        let point = [1., 1., z as f64];
        assert_eq!(esp.sample(point), potential(point));
    }
}

#[test]
fn esp_interpolates_on_a_skew_grid_and_range_keeps_the_mesh_key() {
    let grid = Lattice {
        origin: [-2., -2., -2.],
        axes: [[0.25, 0.05, 0.], [0., 0.22, 0.], [0.01, 0., 0.2]],
        size: [17; 3],
    };
    // A cubic Cartesian field stays cubic along each skew lattice axis.
    let potential = |[x, y, z]: [f64; 3]| (x * x * x + 2. * y - z * z + x * y * z) as f32;
    let mut volume = volume(vec![
        field("Density", Kind::Density, grid, |p| {
            (1. - p.into_iter().map(|v| v * v).sum::<f64>()) as f32
        }),
        field("ESP", Kind::Potential, grid, potential),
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
        for (&point, &value) in mesh.positions.iter().zip(&samples.values) {
            assert!(
                (value - potential(point.map(f64::from))).abs() < 1e-6,
                "{value} at {point:?}"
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
    use reshiki_qcdata::compact::worker;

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
    let worker::Save::Pending(packet) = worker::prepare(&field).unwrap() else {
        panic!("Cube samples should be encoded in the worker");
    };
    assert_eq!(
        worker::finish(&packet).unwrap(),
        serde_json::to_vec_pretty(&field).unwrap()
    );
    let restored: Field = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(*field, restored);
    let from_worker: Field = worker::restore(worker::opened(&field).unwrap()).unwrap();
    assert_eq!(from_worker, restored);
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
fn density_integrates_to_the_occupied_electron_count_and_pairs_with_dense_esp() {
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
    let (fields, placed) = surface_esp(
        lattice,
        density.clone(),
        iso,
        &potential,
        2,
        &canceled,
        &|_| {},
    )
    .unwrap();
    let mut volume = volume(Vec::from(fields));
    volume.geometry = Arc::new(frame);
    volume.placed = Some(placed);
    let mut volume: Volume = serde_json::from_slice(&serde_json::to_vec(&volume).unwrap()).unwrap();
    let (density_field, esp) = volume.pair(0, 1).unwrap();
    assert_eq!(density_field.data().kind, Kind::Density);
    assert_eq!(esp.data().kind, Kind::Potential);
    let cropped = density_field.data().lattice;
    assert!(cropped.covers(esp.data().lattice));
    assert_ne!(cropped.size, lattice.size);
    let [nx, ny, _] = lattice.size;
    let lower: [usize; 3] = std::array::from_fn(|i| {
        ((cropped.origin[i] - lattice.origin[i]) / f64::from(step)).round() as usize
    });
    let [sx, sy, sz] = cropped.size;
    for z in 0..sz {
        for y in 0..sy {
            for x in 0..sx {
                assert_eq!(
                    density_field.data().values[x + sx * (y + sy * z)],
                    density[lower[0] + x + nx * (lower[1] + y + ny * (lower[2] + z))]
                );
            }
        }
    }
    assert!(
        density
            .iter()
            .enumerate()
            .filter(|&(_, &value)| value >= 0.5 * iso)
            .all(|(i, _)| {
                let node = [i % nx, i / nx % ny, i / (nx * ny)];
                (0..3).all(|j| (lower[j]..lower[j] + cropped.size[j]).contains(&node[j]))
            })
    );
    let origin = esp.data().lattice.origin.map(|v| v / ANGSTROM_PER_BOHR);
    let first = potential.values(&[origin], 1, &canceled, &|_| {}).unwrap()[0] as f32;
    assert_eq!(esp.data().values[0], first);
    assert_eq!(volume.mapping(0), Some((0, 1)));
    assert_eq!(volume.mapping(1), Some((0, 1)));

    for iso in [0.5 * iso, iso, 2. * iso] {
        volume.placed.as_mut().unwrap().iso = iso;
        volume.validate().unwrap();
        let meshes = volume.build().unwrap().meshes(1).unwrap();
        for mesh in meshes.iter() {
            assert!(!mesh.triangles.is_empty());
            let samples = mesh.esp.as_ref().unwrap();
            assert_eq!(samples.values.len(), mesh.positions.len());
            assert!(samples.values.iter().all(|v| v.is_finite()));
            assert!(samples.values.iter().any(|v| *v != 0.));
        }
    }

    // 216k density nodes scale the ESP step by the cube root of 2.16.
    let fine = Lattice {
        origin: [1.; 3],
        axes: [[0.02, 0., 0.], [0., 0.02, 0.], [0., 0., 0.02]],
        size: [60; 3],
    };
    let ([_, esp], _) = surface_esp(
        fine,
        vec![1.; 60 * 60 * 60],
        iso,
        &potential,
        2,
        &canceled,
        &|_| {},
    )
    .unwrap();
    let coarse = esp.data().lattice;
    assert_eq!(coarse.size, [47; 3]);
    assert!(coarse.covers(fine));
}
