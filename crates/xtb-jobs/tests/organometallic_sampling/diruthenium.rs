//! Synthetic ligand variants on the four-bridge g-xTB fixture. See
//! tests/fixtures/xtb/diruthenium_tetrahydride.md for the atom numbering.
use super::{Complex, Frame, TAU, V, qc_input};

fn tetrahedral(axis: V, outward: V, phase_degrees: f64) -> [V; 3] {
    let u = (outward - axis * axis.dot(outward)).normalize();
    let v = axis.cross(u);
    std::array::from_fn(|i| {
        let (s, c) = (TAU * i as f64 / 3. + phase_degrees.to_radians()).sin_cos();
        axis / 3. + (c * u + s * v) * (8.0_f64.sqrt() / 3.)
    })
}

pub(super) fn variants() -> Vec<Complex> {
    let source = qc_input::parse_xyz(include_str!(
        "../../../../tests/fixtures/xtb/diruthenium_tetrahydride_gxtb.xyz"
    ))
    .unwrap();
    let p = |i: usize| V::from(source.positions_angstrom[i]);
    let mut cases = vec![];
    for (name, caps) in [
        ("Cp2Ru2H4", ["HHHHH", "HHHHH"]),
        ("(MeCp)2Ru2H4", ["MHHHH", "MHHHH"]),
        ("CpMe2-Cp*Ru2H4", ["MHMHH", "MMMMM"]),
        ("Cpdd2Ru2H4", ["BBHBH", "BBHBH"]),
    ] {
        let mut atoms = vec![("Ru", p(0)), ("Ru", p(1))];
        for (side, mask) in caps.iter().enumerate() {
            let start = 2 + 25 * side;
            for (i, sub) in mask.bytes().enumerate() {
                let carbon = p(start + i);
                atoms.push(("C", carbon));
                let methyl = p(start + 5 + i);
                let axis = (methyl - carbon).normalize();
                match sub {
                    b'H' => atoms.push(("H", carbon + 1.08 * axis)),
                    b'M' => {
                        atoms.push(("C", methyl));
                        for j in 0..3 {
                            atoms.push(("H", p(start + 10 + 3 * i + j)));
                        }
                    }
                    b'B' => {
                        // 1,2,4-tri-tert-butyl Cp. Splay the adjacent substituents
                        // by ~10° each and stagger their methyl tripods.
                        let (splay, phase) = match i {
                            0 => (-0.18, 40.),
                            1 => (0.18, -10.),
                            _ => (0., 0.),
                        };
                        let axis = (axis + V::Z.cross(axis) * splay).normalize();
                        let normal = V::Z * carbon.z.signum();
                        let center = carbon + 1.53 * axis;
                        atoms.push(("C", center));
                        for arm in tetrahedral(axis, normal, -phase * normal.z) {
                            let terminal = center + 1.53 * arm;
                            atoms.push(("C", terminal));
                            for h in tetrahedral(arm, axis, 0.) {
                                atoms.push(("H", terminal + 1.09 * h));
                            }
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
        atoms.extend((52..56).map(|i| ("H", p(i))));
        cases.push(Complex::new(name, atoms, 0));
    }
    cases
}

// Every dimer has the two Ru atoms first and four hydrides last.
pub(super) fn distances(frame: &Frame) {
    let p = |i: usize| V::from(frame.positions_angstrom[i]);
    let mut carbons = vec![];
    let mut hydrides = vec![];
    let mut bridges = 0;
    for (i, &z) in frame.numbers.iter().enumerate().skip(2) {
        let distances = [p(i).distance(p(0)), p(i).distance(p(1))];
        if z == 6 {
            carbons.extend(distances.into_iter().filter(|&r| r < 2.53));
        } else if i >= frame.numbers.len() - 4 {
            bridges += usize::from(distances.iter().all(|&r| r < 2.0));
            hydrides.extend(distances.into_iter().filter(|&r| r < 2.0));
        }
    }
    carbons.sort_by(f64::total_cmp);
    hydrides.sort_by(f64::total_cmp);
    assert_eq!(carbons.len(), 10);
    assert_eq!(hydrides.len(), 4 + bridges);
    eprintln!(
        "  {bridges} bridges, Ru–Ru {:.4}, Ru–C {:.4}…{:.4}, Ru–H {:.4}…{:.4} Å",
        p(0).distance(p(1)),
        carbons[0],
        carbons[9],
        hydrides[0],
        hydrides.last().unwrap()
    );
}
