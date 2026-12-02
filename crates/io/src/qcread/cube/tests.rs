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
    let input = format!("{HEADER}{SAMPLES}");
    for (name, expected) in [
        ("water.scfp.cube", Kind::Density),
        ("water.scfp.esp.cube", Kind::Potential),
        ("water.eldens.cube", Kind::Density),
        ("water.homo.cub", Kind::Density), // The comments also name density.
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
        (HEADER.replace("2 .5", "-2 .5"), "same unit sign"),
        (HEADER.replace("2 .5", "2000000 .5"), "too large"),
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
