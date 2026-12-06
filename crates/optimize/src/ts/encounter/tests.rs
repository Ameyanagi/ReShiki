use super::*;
use crate::ANGSTROM_PER_BOHR;

/// Bohr coordinates from ångström rows.
fn bohr(rows: &[[f64; 3]]) -> Vec<f64> {
    rows.iter()
        .flatten()
        .map(|v| v / ANGSTROM_PER_BOHR)
        .collect()
}

fn point(x: &[f64], i: usize) -> Vector {
    [x[3 * i], x[3 * i + 1], x[3 * i + 2]]
}

fn distance(x: &[f64], a: usize, b: usize) -> f64 {
    norm(sub(point(x, a), point(x, b)))
}

/// The cosine of the angle a–b–c.
fn bend(x: &[f64], a: usize, b: usize, c: usize) -> f64 {
    dot(
        unit(sub(point(x, a), point(x, b))),
        unit(sub(point(x, c), point(x, b))),
    )
}

/// Methyl bromide, C first, around the origin.
const METHYL_BROMIDE: [[f64; 3]; 5] = [
    [0., 0., 0.],
    [0., 0., 1.94],
    [1.03, 0., -0.36],
    [-0.52, 0.89, -0.36],
    [-0.52, -0.89, -0.36],
];

#[test]
fn a_nucleophile_meets_carbon_from_the_side_opposite_its_leaving_group() {
    // Cl⁻ first, then CH3Br; and the other way round.
    let reach = PLACED_RADIUS_FACTOR * (covalent_radius(6) + covalent_radius(17));
    for chloride_first in [true, false] {
        let (numbers, rows, split, chlorine, carbon, bromine) = if chloride_first {
            let mut rows = vec![[3., 3., 3.]];
            rows.extend(METHYL_BROMIDE);
            (vec![17, 6, 35, 1, 1, 1], rows, 1, 0, 1, 2)
        } else {
            let mut rows = METHYL_BROMIDE.to_vec();
            rows.push([3., 3., 3.]);
            (vec![6, 35, 1, 1, 1, 17], rows, 5, 5, 0, 1)
        };
        let start = bohr(&rows);
        let complex = encounter_complex(
            &numbers,
            &start,
            split,
            &[(chlorine, carbon)],
            &[(carbon, bromine)],
        )
        .unwrap();
        assert!((distance(&complex, chlorine, carbon) - reach).abs() < 1e-9);
        assert!(
            bend(&complex, chlorine, carbon, bromine) < -0.9999,
            "Cl–C–Br is linear"
        );
        for i in (0..numbers.len()).filter(|&i| i != chlorine) {
            assert_eq!(
                point(&complex, i),
                point(&start, i),
                "the methyl bromide stays"
            );
        }
    }
}

#[test]
fn a_base_takes_a_proton_on_the_donor_hydrogen_line_with_its_lone_pair_first() {
    // H–Cl, then NH3 whose hydrogens point every way but the lone pair.
    let numbers = [1, 17, 7, 1, 1, 1];
    let start = bohr(&[
        [0., 0., 0.],
        [0., 0., -1.27],
        [5., 5., 5.],
        [5.94, 5., 5.33],
        [4.53, 5.81, 5.33],
        [4.53, 4.19, 5.33],
    ]);
    let complex = encounter_complex(&numbers, &start, 2, &[(0, 2)], &[(0, 1)]).unwrap();
    assert!(bend(&complex, 1, 0, 2) < -0.9999, "Cl–H···N is linear");
    let toward = unit(sub(point(&complex, 0), point(&complex, 2)));
    for hydrogen in 3..6 {
        let arm = unit(sub(point(&complex, hydrogen), point(&complex, 2)));
        assert!(
            dot(arm, toward) < 0.,
            "N's hydrogens face away from the proton"
        );
    }
    assert_eq!(&complex[..6], &start[..6], "HCl stays");
}

#[test]
fn the_moved_molecule_turns_its_arms_away_from_the_fixed_one() {
    // Water's O adds to a bent fragment whose arm leans toward the approach:
    // the best turn keeps every other contact well apart.
    let numbers = [6, 1, 1, 8, 1, 1];
    let start = bohr(&[
        [0., 0., 0.],
        [1.09, 0., 0.],
        [-0.36, 1.03, 0.],
        [4., 4., 4.],
        [4.96, 4., 4.],
        [3.76, 4.93, 4.],
    ]);
    let complex = encounter_complex(&numbers, &start, 3, &[(0, 3)], &[]).unwrap();
    for i in 0..3 {
        for j in 3..6 {
            if (i, j) != (0, 3) {
                let sum = covalent_radius(numbers[i]) + covalent_radius(numbers[j]);
                assert!(distance(&complex, i, j) > 1.5 * sum, "{i}–{j} too close");
            }
        }
    }
    // And it is the best of the twelve turns.
    let approach = unit(sub(point(&complex, 3), point(&complex, 0)));
    let best = (0..SPINS)
        .map(|k| {
            let angle = std::f64::consts::TAU * k as f64 / SPINS as f64;
            let o = point(&complex, 3);
            (4..6)
                .flat_map(|h| {
                    let turned = add(o, rotate(sub(point(&complex, h), o), approach, angle));
                    (0..3).map(move |i| (i, turned))
                })
                .map(|(i, p)| {
                    norm(sub(p, point(&complex, i)))
                        / (covalent_radius(numbers[i]) + covalent_radius(1))
                })
                .fold(f64::INFINITY, f64::min)
        })
        .fold(0., f64::max);
    let chosen = (0..3)
        .flat_map(|i| (4..6).map(move |h| (i, h)))
        .map(|(i, h)| distance(&complex, i, h) / (covalent_radius(numbers[i]) + covalent_radius(1)))
        .fold(f64::INFINITY, f64::min);
    assert!(
        chosen >= best - 1e-9,
        "a better turn exists: {chosen} < {best}"
    );
}

/// A trigonal CH₃⁺ in the xy plane, its open face +z, with a neon atom
/// `blockers` sits on: water's O must not land on it.
fn crowded_cation(blockers: &[f64]) -> (Vec<u8>, Vec<f64>, usize) {
    let mut numbers = vec![6, 1, 1, 1];
    let mut rows = vec![
        [0., 0., 0.],
        [1.09, 0., 0.],
        [-0.545, 0.944, 0.],
        [-0.545, -0.944, 0.],
    ];
    for &z in blockers {
        numbers.push(10);
        rows.push([0., 0., z]);
    }
    let split = numbers.len();
    numbers.extend([8, 1, 1]);
    rows.extend([[9., 9., 9.], [9.96, 9., 9.], [8.76, 9.93, 9.]]);
    (numbers, bohr(&rows), split)
}

#[test]
fn a_crowded_face_is_left_for_the_other_one() {
    let (numbers, start, split) = crowded_cation(&[4.35]);
    let complex = encounter_complex(&numbers, &start, split, &[(0, split)], &[]).unwrap();
    assert!(point(&complex, split)[2] < 0., "O comes from below");
    for i in 0..split {
        for j in split..numbers.len() {
            if (i, j) != (0, split) {
                let sum = covalent_radius(numbers[i]) + covalent_radius(numbers[j]);
                assert!(distance(&complex, i, j) >= sum, "{i}–{j} overlap");
            }
        }
    }
}

#[test]
fn both_faces_crowded_is_an_error() {
    let (numbers, start, split) = crowded_cation(&[4.35, -4.35]);
    assert!(matches!(
        encounter_complex(&numbers, &start, split, &[(0, split)], &[]),
        Err(TsError::Invalid(_))
    ));
}

/// CO₂'s neighbours cancel: hydride meets carbon at right angles to the
/// O=C=O line, however the molecule lies.
#[test]
fn a_linear_centre_is_approached_from_the_side() {
    for axis in [[0., 0., 1.], [1., 0., 0.], [0.6, 0., 0.8]] {
        let o = axis.map(|v| v * 1.16);
        let numbers = [6, 8, 8, 1];
        let start = bohr(&[[0., 0., 0.], o, o.map(|v| -v), [5., 5., 5.]]);
        let complex = encounter_complex(&numbers, &start, 3, &[(0, 3)], &[]).unwrap();
        assert!(bend(&complex, 3, 0, 1).abs() < 1e-9, "H–C–O is square");
    }
}

/// s-cis butadiene, its terminal carbons C1 (0) and C4 (3) in the xy plane,
/// and ethene: with C1–C5 placed, the turn brings C4 near C6 too.
#[test]
fn a_second_forming_pair_starts_near() {
    let carbons = [
        [-1.42, 1.17, 0.],
        [-0.74, 0., 0.],
        [0.74, 0., 0.],
        [1.42, 1.17, 0.],
    ];
    let mut rows = carbons.to_vec();
    // Two H on each end carbon, one on each middle one, in the plane.
    let hydrogen = |c: Vector, across: Vector, angle: f64| {
        let toward = unit(sub(across, c));
        add(c, scale(rotate(toward, [0., 0., 1.], angle), 1.09))
    };
    let third = 2. * std::f64::consts::PI / 3.;
    for (c, n, turns) in [(0, 1, [third, -third]), (3, 2, [third, -third])] {
        for angle in turns {
            rows.push(hydrogen(carbons[c], carbons[n], angle));
        }
    }
    rows.push(add(carbons[1], [-0.55, -0.95, 0.]));
    rows.push(add(carbons[2], [0.55, -0.95, 0.]));
    let split = rows.len();
    rows.extend([
        [9., 9., 9.],
        [10.33, 9., 9.],
        [8.43, 9.92, 9.],
        [8.43, 8.08, 9.],
        [10.9, 9.92, 9.],
        [10.9, 8.08, 9.],
    ]);
    let mut numbers = vec![6; 4];
    numbers.extend([1; 6]);
    numbers.extend([6, 6, 1, 1, 1, 1]);
    let start = bohr(&rows);
    let (c5, c6) = (split, split + 1);
    let complex = encounter_complex(&numbers, &start, split, &[(0, c5), (3, c6)], &[]).unwrap();
    // Of the twelve turns about the C1–C5 line, the chosen one has C4–C6
    // the shortest.
    let axis = unit(sub(point(&complex, c5), point(&complex, 0)));
    let shortest = (0..SPINS)
        .map(|k| {
            let angle = std::f64::consts::TAU * k as f64 / SPINS as f64;
            let c6 = add(
                point(&complex, c5),
                rotate(sub(point(&complex, c6), point(&complex, c5)), axis, angle),
            );
            norm(sub(c6, point(&complex, 3)))
        })
        .fold(f64::INFINITY, f64::min);
    let chosen = distance(&complex, 3, c6);
    assert!(chosen <= shortest + 1e-9, "C4–C6 {chosen} > {shortest}");
}

#[test]
fn a_complex_needs_a_forming_bond_between_two_molecules() {
    let numbers = [17, 6, 35, 1, 1, 1];
    let mut rows = vec![[3., 3., 3.]];
    rows.extend(METHYL_BROMIDE);
    let start = bohr(&rows);
    for (split, form) in [(0, (0, 1)), (6, (0, 1)), (1, (1, 2))] {
        assert!(matches!(
            encounter_complex(&numbers, &start, split, &[form], &[]),
            Err(TsError::Invalid(_))
        ));
    }
}

/// Writes the SN2 complex built from Cl⁻ and CH3Br as XYZ to
/// `RESHIKI_ENCOUNTER_XYZ`, for a search with `reshiki --cli ts`.
#[test]
#[ignore = "writes a file for a manual search"]
fn write_the_sn2_encounter_complex() {
    let Some(path) = std::env::var_os("RESHIKI_ENCOUNTER_XYZ") else {
        return;
    };
    let numbers = [6, 35, 1, 1, 1, 17];
    let mut rows = METHYL_BROMIDE.to_vec();
    rows.push([3., 3., 3.]);
    let complex = encounter_complex(&numbers, &bohr(&rows), 5, &[(0, 5)], &[(0, 1)]).unwrap();
    let symbols = ["C", "Br", "H", "H", "H", "Cl"];
    let mut text = String::from("6\nCl- + CH3Br encounter complex\n");
    for (i, symbol) in symbols.iter().enumerate() {
        let [x, y, z] = point(&complex, i).map(|v| v * ANGSTROM_PER_BOHR);
        text.push_str(&format!("{symbol} {x:.6} {y:.6} {z:.6}\n"));
    }
    std::fs::write(path, text).unwrap();
}
