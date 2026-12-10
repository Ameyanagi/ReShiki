use super::*;

const HEADER: &str =
    "Water density\nFirst axis outermost\n1 1 2 3\n2 .5 0 0\n2 0 .5 0\n2 0 0 .5\n8 7.5 4 5 6\n";
const SAMPLES: &str = "0 1 2 3D+00\n 4 5 6 7\n";

#[test]
fn reads_comments_atoms_bohr_and_sample_order() {
    let cube = read("water.cub", format!("{HEADER}{SAMPLES}").as_bytes()).unwrap();
    assert_eq!(cube.comments, ["Water density", "First axis outermost"]);
    assert_eq!(cube.geometry.numbers, [8]);
    assert_eq!(
        cube.geometry.positions_angstrom,
        [[4., 5., 6.].map(|v| v * ANGSTROM_PER_BOHR)]
    );
    let field = cube.fields[0].data();
    assert_eq!(field.kind, Kind::Density);
    assert_eq!(
        field.lattice.origin,
        [1., 2., 3.].map(|v| v * ANGSTROM_PER_BOHR)
    );
    assert_eq!(field.lattice.axes[2][2], 0.5 * ANGSTROM_PER_BOHR);
    assert_eq!(field.values, [0., 4., 2., 6., 1., 5., 3., 7.]);
}

#[test]
fn reads_angstroms_and_interleaved_fields() {
    let header = HEADER
        .replace("1 1 2 3\n", "1 1 2 3 2\n")
        .replace("\n2 ", "\n-2 ");
    let samples = "0 10 1 11 2 12 3 13 4 14 5 15 6 16 7 17";
    let cube = read("water.cube", format!("{header}{samples}").as_bytes()).unwrap();
    assert_eq!(cube.geometry.positions_angstrom, [[4., 5., 6.]]);
    assert_eq!(cube.fields[0].data().lattice.axes[0], [0.5, 0., 0.]);
    assert_eq!(cube.fields[0].data().lattice.origin, [1., 2., 3.]);
    assert_eq!(
        cube.fields[0].data().values,
        [0., 4., 2., 6., 1., 5., 3., 7.]
    );
    assert_eq!(
        cube.fields[1].data().values,
        [10., 14., 12., 16., 11., 15., 13., 17.]
    );
    assert_eq!(cube.fields[1].data().label, "water.cube · Field 2");
}

#[test]
fn negative_atoms_read_wrapped_orbital_indices() {
    let header = HEADER.replace("1 1 2 3\n", "-1 1 2 3\n");
    let samples = (0..8).map(|i| format!("{i} -{i} ")).collect::<String>();
    let cube = read("water.cub", format!("{header}2 5\n6\n{samples}").as_bytes()).unwrap();
    assert_eq!(cube.fields[0].data().label, "water.cub · MO 5");
    assert_eq!(cube.fields[1].data().label, "water.cub · MO 6");
    assert_eq!(cube.fields[1].data().kind, Kind::Orbital);
    assert_eq!(
        cube.fields[1].data().values,
        [0., -4., -2., -6., -1., -5., -3., -7.]
    );
}

#[test]
fn recognizes_orca_names_for_esp_mapping() {
    let input = format!("{HEADER}{SAMPLES}").replace("Water density", "Water");
    for (name, expected) in [
        ("water.scfp.cube", Kind::Density),
        ("water.scfp.esp.cube", Kind::Potential),
        ("water.eldens.cube", Kind::Density),
        ("water.homo.cub", Kind::Orbital),
    ] {
        assert_eq!(
            read(name, input.as_bytes()).unwrap().fields[0].data().kind,
            expected
        );
    }
}

#[test]
fn rejects_malformed_or_unbounded_input() {
    for (input, error) in [
        ("comment".into(), "header"),
        (format!("{HEADER}0 1 2"), "ends"),
        (format!("{HEADER}{SAMPLES}9"), "more values"),
        (format!("{HEADER}NaN 1 2 3 4 5 6 7"), "Line 8"),
        (format!("{HEADER}1e200 1 2 3 4 5 6 7"), "supported range"),
        (HEADER.replace("2 .5", "2 0"), "degenerate"),
        (HEADER.replace("8 7.5", "119 7.5"), "atom record"),
        (
            HEADER.replace("1 1 2 3\n", "-1 1 2 3\n"),
            "missing its orbital",
        ),
    ] {
        let got = read("bad.cube", input.as_bytes()).unwrap_err().to_string();
        assert!(got.contains(error), "{got}");
    }
}

#[test]
fn first_comment_and_filename_do_not_override_the_field_description() {
    let source = format!("{HEADER}{SAMPLES}").replace(
        "Water density\nFirst axis outermost",
        "ESP charges water\nElectron density",
    );
    let cube = read("job.esp.cube", source.as_bytes()).unwrap();
    assert_eq!(cube.fields[0].data().kind, Kind::Density);
}

#[test]
fn mixed_voxel_counts_take_units_from_the_first_axis() {
    let source = format!("{HEADER}{SAMPLES}").replace("2 .5 0 0", "-2 .5 0 0");
    let cube = read("mixed.cube", source.as_bytes()).unwrap();
    assert_eq!(cube.fields[0].data().lattice.size, [2; 3]);
    assert_eq!(cube.geometry.positions_angstrom, [[4., 5., 6.]]);
}

#[test]
fn large_cubes_resample_to_the_original_endpoints() {
    let n = 160;
    let mut source =
        format!("Title\nDensity\n1 0 0 0\n-{n} .2 0 0\n-{n} 0 .2 0\n-{n} 0 0 .2\n6 6 0 0 0\n");
    let samples = ["0 ", "1 ", "2 ", "3 ", "4 ", "5 ", "6 ", "7 "];
    for x in 0..n {
        for y in 0..n {
            for z in 0..n {
                source.push_str(samples[4 * (x % 2) + 2 * (y % 2) + z % 2]);
            }
        }
        source.push('\n');
    }
    let cube = read("large.cube", source.as_bytes()).unwrap();
    let field = cube.fields[0].data();
    assert_eq!(field.lattice.size, [80; 3]);
    assert_eq!(
        cube.warning.as_deref(),
        Some("Reduced the cube grid from 160 × 160 × 160 to 80 × 80 × 80 samples")
    );
    let span = field.lattice.axes[0][0] * 79.;
    assert!((span - 31.8).abs() < 1e-12);
    let sample = |x: usize, y: usize, z: usize| field.values[x + 80 * (y + 80 * z)];
    assert_eq!(sample(0, 0, 0), 0.);
    assert_eq!(sample(39, 39, 39), 0.);
    assert_eq!(sample(40, 39, 39), 4.);
    assert_eq!(sample(39, 40, 39), 2.);
    assert_eq!(sample(39, 39, 40), 1.);
    assert_eq!(sample(79, 79, 79), 7.);
}

#[test]
fn gaussian_value_and_gradient_columns_are_named() {
    let header = HEADER
        .replace("First axis outermost", "Density and gradient")
        .replace("1 1 2 3\n", "1 1 2 3 4\n");
    let body = format!("{header}{}", "0 1 2 3 ".repeat(8));
    let cube = read("gradient.cube", body.as_bytes()).unwrap();
    assert_eq!(cube.fields[0].data().kind, Kind::Density);
    for (field, axis) in cube.fields.iter().skip(1).zip(["X", "Y", "Z"]) {
        assert!(field.data().label.ends_with(&format!("Gradient {axis}")));
    }
}

#[test]
fn scalar_cubes_read_back_their_lattice_kind_geometry_and_order() {
    let lattice = Lattice {
        origin: [-1.5, 0.25, 2.],
        axes: [[0.2, 0., 0.], [0., 0.3, 0.], [0., 0., 0.1]],
        size: [2, 3, 7],
    };
    let values: Vec<f32> = (0..42).map(|i| (i as f32 - 20.) * 1.5e-3).collect();
    let atoms = ([8, 1].as_slice(), [[0., 0., 0.], [0.96, 0., 0.]].as_slice());
    for (comments, kind) in [
        (
            [
                "ReShiki gfn2 electron density",
                "bohr^-3 spin-summed valence electrons",
            ],
            Kind::Density,
        ),
        (
            [
                "ReShiki gfn2 electrostatic potential",
                "hartree/e from the nuclei and spin-summed valence electrons",
            ],
            Kind::Potential,
        ),
    ] {
        let text = write_scalar(comments, atoms, &lattice, &values);
        let cube = read("field.cube", text.as_bytes()).unwrap();
        assert_eq!(cube.comments, comments);
        assert_eq!(cube.geometry.numbers, [8, 1]);
        let close = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
        assert!(close(cube.geometry.positions_angstrom[1], [0.96, 0., 0.]));
        let field = cube.fields[0].data();
        assert_eq!(field.kind, kind);
        assert_eq!(field.lattice.size, lattice.size);
        assert!(close(field.lattice.origin, lattice.origin));
        assert!((0..3).all(|i| close(field.lattice.axes[i], lattice.axes[i])));
        assert_eq!(field.values.len(), values.len());
        assert!(
            field
                .values
                .iter()
                .zip(&values)
                .all(|(a, b)| (a - b).abs() <= 1e-5 * b.abs())
        );
    }
}
