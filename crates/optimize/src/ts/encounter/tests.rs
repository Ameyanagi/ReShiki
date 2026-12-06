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
    let worst = (0..SPINS)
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
        .fold(f64::INFINITY, f64::min);
    let chosen = (0..3)
        .flat_map(|i| (4..6).map(move |h| (i, h)))
        .map(|(i, h)| distance(&complex, i, h) / (covalent_radius(numbers[i]) + covalent_radius(1)))
        .fold(f64::INFINITY, f64::min);
    assert!(chosen > worst, "a worse turn exists and was not taken");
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
