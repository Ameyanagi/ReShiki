// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use reshiki::models3d::surface::volume::{FieldData, Lattice};

fn cube(name: &str, samples: &str) -> Arc<Field> {
    let content = format!(
        "Current density\nTest\n1 1 2 3\n-2 1 0 0\n-2 0.5 1 0\n-2 0 0 2\n6 6 0 0 0\n{samples}\n"
    );
    reshiki::qcread::cube::read(name, content.as_bytes())
        .unwrap()
        .fields
        .remove(0)
}

#[test]
fn gaussian_starter_uses_frame_and_leaves_the_axis_for_postprocessing() {
    use reshiki::{qc_input::CurrentPreset, qcdata::Frame};
    let deck =
        |frame: &Frame, axis: Axis| CurrentPreset::GaussianGiao.deck(frame, &axis.to_string());
    let mut frame = Frame {
        numbers: vec![6, 1],
        positions_angstrom: vec![[0.; 3], [1.25, -0.5, 0.]],
        charge: 1,
        multiplicity: 1,
        isotopes: vec![],
        masses_amu: vec![],
        drawing_atoms: vec![],
    };
    let x = deck(&frame, Axis::X).unwrap();
    assert!(x.contains("PBE1PBE/Def2TZVP NMR=GIAO"));
    assert!(x.contains("NoSymm"));
    assert!(x.contains("response matrix export"));
    assert!(x.contains("along +X\n\n1 1\n C"));
    assert!(x.contains("1.25000000"));
    assert!(x.contains("-0.50000000"));
    assert_eq!(x.replace("+X", "+Z"), deck(&frame, Axis::Z).unwrap());
    frame.multiplicity = 2;
    assert!(deck(&frame, Axis::Y).is_err());
}

#[test]
fn filename_assigns_components_and_cube_order_maps_to_skewed_cartesian_positions() {
    let acid = cube("sample_ACID.cube", "1 2 3 4 5 6 7 8");
    let x = cube("sample-jX.CUBE", "0 0 -2 0 0 0 0 0");
    let y = cube("sample.Jy.cub", "0 0 4 0 0 0 0 0");
    let z = cube("JZ.cube", "0 0 5 0 0 0 0 0");
    let scalar = prepare(std::slice::from_ref(&acid), Axis::Z).unwrap();
    assert!(scalar.arrows.is_empty());
    assert!(Arc::ptr_eq(scalar.scalar.as_ref().unwrap(), &acid));
    let components = [z, x, y];
    let vectors = prepare(&components, Axis::Y).unwrap();
    assert!(vectors.scalar.is_none());
    assert_eq!(vectors.axis, Axis::Y);
    assert_eq!(
        vectors.arrows,
        [Arrow {
            position: [1.5, 3., 3.],
            vector: [-2., 4., 5.],
        }]
    );
    let [z, x, y] = components;
    let combined = prepare(&[x, acid.clone(), z, y], Axis::X).unwrap();
    assert_eq!(combined.scalar, Some(acid));
    assert_eq!(combined.arrows, vectors.arrows);
}

#[test]
fn reject_missing_ambiguous_and_misaligned_data() {
    let x = cube("Jx.cube", "1 2 3 4 5 6 7 8");
    let y = cube("Jy.cube", "1 2 3 4 5 6 7 8");
    let z = cube("Jz.cube", "1 2 3 4 5 6 7 8");
    let unrelated = cube("density.cube", "1 2 3 4 5 6 7 8");
    assert!(prepare(&[], Axis::X).is_err());
    assert!(prepare(&[cube("acid.cube", "-1 2 3 4 5 6 7 8")], Axis::X).is_err());
    assert!(prepare(&[unrelated], Axis::X).is_err());
    assert!(prepare(&[x.clone(), y.clone()], Axis::X).is_err());
    assert!(prepare(&[x.clone(), y.clone(), z.clone(), z.clone()], Axis::X).is_err());
    let mut shifted = z.data().clone();
    shifted.lattice.origin[1] += 0.1;
    let shifted = Arc::new(Field::try_from(shifted).unwrap());
    assert!(prepare(&[x, y, shifted], Axis::X).is_err());
}

#[test]
fn binning_preserves_a_peak_between_stride_samples_without_creating_vectors() {
    let components = ["Jx", "Jy", "Jz"].map(|label| {
        let mut values = vec![1.; 16 * 16 * 16];
        if label == "Jz" {
            values[1 + 16 + 256] = -7.;
        }
        Arc::new(
            Field::try_from(FieldData {
                label: label.into(),
                kind: Kind::Scalar,
                lattice: Lattice {
                    origin: [0.; 3],
                    axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                    size: [16; 3],
                },
                values,
            })
            .unwrap(),
        )
    });
    let data = prepare(&components, Axis::Z).unwrap();
    assert_eq!(data.arrows.len(), 512);
    assert_eq!(
        data.arrows[0],
        Arrow {
            position: [1.; 3],
            vector: [1., 1., -7.],
        }
    );
}

#[test]
fn gimic_cartesian_grid_preserves_peak_and_converts_bohr_once() {
    let arrows =
        jvec(b"# x y z Jx Jy Jz\n0 0 0 0 0 0\n1 2 0 1 0 0\n1.01 2.01 0 0 -3.2D-2 4\n").unwrap();
    assert_eq!(arrows.len(), 1);
    assert_eq!(
        arrows[0].position,
        [1.01 * ANGSTROM_PER_BOHR, 2.01 * ANGSTROM_PER_BOHR, 0.]
    );
    assert_eq!(arrows[0].vector, [0., -0.032, 4.]);
    for bad in [
        "",
        "0 1 2 0 0 0",
        "0 1 2 NaN 1 1",
        "0 1 2 3 4",
        "0 1 2 3 4 5 6",
    ] {
        assert!(jvec(bad.as_bytes()).is_err());
    }
}
