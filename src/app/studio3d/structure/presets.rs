//! Built-in molecular, crystal and slab structures.
use super::{Bond3, Lattice, Preset, Structure, atom};

impl Structure {
    pub(in super::super) fn preset(preset: Preset) -> Self {
        let mut s = match preset {
            Preset::Benzene => preset_benzene(),
            Preset::Caffeine => preset_caffeine(),
            Preset::Ferrocene => preset_ferrocene(),
            Preset::Ethanol => preset_ethanol(),
            Preset::NaCl => preset_nacl(),
            Preset::Silicon => preset_silicon(),
            Preset::TiO2Rutile => preset_tio2(),
            Preset::CsPbI3Perovskite => preset_perovskite(),
            Preset::Pt111Slab => preset_pt111_slab(),
            Preset::Polyethylene => polymer(
                preset,
                include_str!("../../../../assets/examples/polymers/pe.extxyz"),
            ),
            Preset::IsotacticPp => polymer(
                preset,
                include_str!("../../../../assets/examples/polymers/ipp.extxyz"),
            ),
            Preset::Pet => polymer(
                preset,
                include_str!("../../../../assets/examples/polymers/pet.extxyz"),
            ),
        };
        if s.bonds.is_empty() {
            s.detect_bonds();
        } else {
            s.normalize_bonds();
        }
        s
    }
}

// Share the exact periodic inputs and atom order with the CLI tutorial.
fn polymer(preset: Preset, source: &str) -> Structure {
    let mut structure = Structure::empty();
    structure.name = preset.label().to_owned();
    let Ok(input) = reshiki::crystal::read_xyz_frame(source) else {
        structure
            .notes
            .push("Invalid built-in polymer coordinates".into());
        return structure;
    };
    let Some(frame) = input.frames.first() else {
        return structure;
    };
    for (&(z, _), &xyz) in input.nuclei.iter().zip(&frame.positions) {
        let Some(element) = reshiki::chemistry::ELEMENTS.get(usize::from(z)) else {
            return Structure::empty();
        };
        structure.atoms.push(atom(element.symbol, xyz));
    }
    structure.cell = frame.lattice.map(|vectors| Lattice { vectors });
    structure
}

fn preset_benzene() -> Structure {
    let mut atoms = Vec::with_capacity(12);
    let r_c = 1.395;
    let r_h = 2.48;
    for k in 0..6 {
        let th = f64::from(k) * std::f64::consts::FRAC_PI_3;
        atoms.push(atom("C", [r_c * th.cos(), r_c * th.sin(), 0.0]));
    }
    for k in 0..6 {
        let th = f64::from(k) * std::f64::consts::FRAC_PI_3;
        atoms.push(atom("H", [r_h * th.cos(), r_h * th.sin(), 0.0]));
    }
    let mut bonds = Vec::with_capacity(12);
    for k in 0..6 {
        bonds.push(Bond3 {
            a: k,
            b: (k + 1) % 6,
            order: if k % 2 == 0 { 2 } else { 1 },
        });
        bonds.push(Bond3 {
            a: k,
            b: k + 6,
            order: 1,
        });
    }
    Structure {
        name: "Benzene".into(),
        display_formula: Some("C₆H₆".into()),
        space_group: Some("D₆h".into()),
        atoms,
        bonds,
        cell: None,
        notes: vec!["Ideal D6h aromatic ring (r_CC = 1.395 Å).".into()],
        crossings: None,
        slab: false,
        constraints: Vec::new(),
    }
}

fn preset_ethanol() -> Structure {
    let atoms = vec![
        atom("C", [-0.748, -0.015, 0.024]),
        atom("C", [0.745, 0.098, -0.091]),
        atom("O", [1.310, -1.163, 0.252]),
        atom("H", [-1.179, 0.976, -0.159]),
        atom("H", [-1.116, -0.713, -0.735]),
        atom("H", [-1.076, -0.369, 1.006]),
        atom("H", [1.092, 0.840, 0.635]),
        atom("H", [1.053, 0.425, -1.091]),
        atom("H", [2.265, -1.084, 0.165]),
    ];
    let bonds = vec![
        Bond3 {
            a: 0,
            b: 1,
            order: 1,
        },
        Bond3 {
            a: 1,
            b: 2,
            order: 1,
        },
        Bond3 {
            a: 0,
            b: 3,
            order: 1,
        },
        Bond3 {
            a: 0,
            b: 4,
            order: 1,
        },
        Bond3 {
            a: 0,
            b: 5,
            order: 1,
        },
        Bond3 {
            a: 1,
            b: 6,
            order: 1,
        },
        Bond3 {
            a: 1,
            b: 7,
            order: 1,
        },
        Bond3 {
            a: 2,
            b: 8,
            order: 1,
        },
    ];
    Structure {
        name: "Ethanol".into(),
        display_formula: Some("C₂H₆O".into()),
        space_group: Some("Cs".into()),
        atoms,
        bonds,
        cell: None,
        notes: vec!["Anti conformer of ethanol.".into()],
        crossings: None,
        slab: false,
        constraints: Vec::new(),
    }
}

fn preset_ferrocene() -> Structure {
    let mut atoms = Vec::with_capacity(21);
    atoms.push(atom("Fe", [0.0, 0.0, 0.0]));
    let r_c = 1.21;
    let r_h = 2.28;
    let z_ring = 1.65;
    for z in [z_ring, -z_ring] {
        for k in 0..5 {
            let th = f64::from(k) * std::f64::consts::TAU / 5.0;
            atoms.push(atom("C", [r_c * th.cos(), r_c * th.sin(), z]));
        }
        for k in 0..5 {
            let th = f64::from(k) * std::f64::consts::TAU / 5.0;
            atoms.push(atom("H", [r_h * th.cos(), r_h * th.sin(), z * 1.02]));
        }
    }
    let mut bonds = Vec::new();
    for ring_base in [1usize, 11usize] {
        for k in 0..5 {
            bonds.push(Bond3 {
                a: 0,
                b: ring_base + k,
                order: 1,
            });
            bonds.push(Bond3 {
                a: ring_base + k,
                b: ring_base + ((k + 1) % 5),
                order: 1,
            });
            bonds.push(Bond3 {
                a: ring_base + k,
                b: ring_base + 5 + k,
                order: 1,
            });
        }
    }
    Structure {
        name: "Ferrocene".into(),
        display_formula: Some("Fe(C₅H₅)₂".into()),
        space_group: Some("D₅h".into()),
        atoms,
        bonds,
        cell: None,
        notes: vec!["Eclipsed D5h organometallic sandwich complex.".into()],
        crossings: None,
        slab: false,
        constraints: Vec::new(),
    }
}

/// True Caffeine (1,3,7-trimethylpurine-2,6-dione, InChIKey RYYVLZVUVIJVGH-UHFFFAOYSA-N)
/// with 3D tetrahedral methyl hydrogens and exact Kekulé bonds (C4=C5, C8=N9, C2=O, C6=O).
fn preset_caffeine() -> Structure {
    let atoms = vec![
        atom("N", [-1.318, 0.562, 0.008]),  // 0: N3 (methylated)
        atom("C", [-0.136, 1.281, -0.004]), // 1: C2 (=O)
        atom("N", [1.048, 0.584, -0.011]),  // 2: N1 (methylated)
        atom("C", [1.076, -0.798, -0.002]), // 3: C6 (=O)
        atom("C", [-0.152, -1.458, 0.006]), // 4: C5 (=C4)
        atom("C", [-1.331, -0.818, 0.011]), // 5: C4
        atom("N", [-0.452, -2.796, 0.009]), // 6: N7 (methylated)
        atom("C", [-1.778, -2.928, 0.015]), // 7: C8 (=N9)
        atom("N", [-2.368, -1.728, 0.016]), // 8: N9
        atom("O", [-0.118, 2.502, -0.008]), // 9: O10 (C2=O)
        atom("O", [2.148, -1.398, -0.006]), // 10: O11 (C6=O)
        atom("C", [-2.608, 1.258, 0.032]),  // 11: Me on N3
        atom("C", [2.318, 1.298, -0.036]),  // 12: Me on N1
        atom("C", [0.516, -3.890, 0.006]),  // 13: Me on N7
        atom("H", [-2.312, -3.878, 0.018]), // 14: H on C8
        atom("H", [-3.402, 0.522, -0.064]), // 15: Me3 H
        atom("H", [-2.696, 1.964, -0.798]), // 16: Me3 H
        atom("H", [-2.708, 1.802, 0.974]),  // 17: Me3 H
        atom("H", [3.128, 0.582, 0.068]),   // 18: Me1 H
        atom("H", [2.388, 2.008, 0.788]),   // 19: Me1 H
        atom("H", [2.412, 1.838, -0.978]),  // 20: Me1 H
        atom("H", [1.527, -3.481, 0.006]),  // 21: Me7 H
        atom("H", [0.372, -4.502, 0.895]),  // 22: Me7 H
        atom("H", [0.372, -4.502, -0.883]), // 23: Me7 H
    ];
    let bonds = vec![
        Bond3 {
            a: 0,
            b: 1,
            order: 1,
        },
        Bond3 {
            a: 1,
            b: 2,
            order: 1,
        },
        Bond3 {
            a: 2,
            b: 3,
            order: 1,
        },
        Bond3 {
            a: 3,
            b: 4,
            order: 1,
        },
        Bond3 {
            a: 4,
            b: 5,
            order: 2,
        }, // C5=C4 ring double bond
        Bond3 {
            a: 5,
            b: 0,
            order: 1,
        },
        Bond3 {
            a: 4,
            b: 6,
            order: 1,
        },
        Bond3 {
            a: 6,
            b: 7,
            order: 1,
        }, // N7–C8 single bond
        Bond3 {
            a: 7,
            b: 8,
            order: 2,
        }, // C8=N9 imidazole double bond
        Bond3 {
            a: 8,
            b: 5,
            order: 1,
        },
        Bond3 {
            a: 1,
            b: 9,
            order: 2,
        }, // C2=O10 carbonyl
        Bond3 {
            a: 3,
            b: 10,
            order: 2,
        }, // C6=O11 carbonyl
        Bond3 {
            a: 0,
            b: 11,
            order: 1,
        }, // N3–Me
        Bond3 {
            a: 2,
            b: 12,
            order: 1,
        }, // N1–Me
        Bond3 {
            a: 6,
            b: 13,
            order: 1,
        }, // N7-Me (1,3,7-trimethylxanthine)
        Bond3 {
            a: 7,
            b: 14,
            order: 1,
        },
        Bond3 {
            a: 11,
            b: 15,
            order: 1,
        },
        Bond3 {
            a: 11,
            b: 16,
            order: 1,
        },
        Bond3 {
            a: 11,
            b: 17,
            order: 1,
        },
        Bond3 {
            a: 12,
            b: 18,
            order: 1,
        },
        Bond3 {
            a: 12,
            b: 19,
            order: 1,
        },
        Bond3 {
            a: 12,
            b: 20,
            order: 1,
        },
        Bond3 {
            a: 13,
            b: 21,
            order: 1,
        },
        Bond3 {
            a: 13,
            b: 22,
            order: 1,
        },
        Bond3 {
            a: 13,
            b: 23,
            order: 1,
        },
    ];
    Structure {
        name: "Caffeine".into(),
        display_formula: Some("C₈H₁₀N₄O₂".into()),
        space_group: Some("Cs".into()),
        atoms,
        bonds,
        cell: None,
        notes: vec!["Purine alkaloid scaffold with Kekulé bond orders.".into()],
        crossings: None,
        slab: false,
        constraints: Vec::new(),
    }
}

fn preset_nacl() -> Structure {
    let a = 5.6402;
    let cell = Lattice {
        vectors: [[a, 0.0, 0.0], [0.0, a, 0.0], [0.0, 0.0, a]],
    };
    let na_fracs = [
        [0.0, 0.0, 0.0],
        [0.0, 0.5, 0.5],
        [0.5, 0.0, 0.5],
        [0.5, 0.5, 0.0],
    ];
    let cl_fracs = [
        [0.5, 0.0, 0.0],
        [0.0, 0.5, 0.0],
        [0.0, 0.0, 0.5],
        [0.5, 0.5, 0.5],
    ];
    let mut atoms = Vec::with_capacity(8);
    for f in na_fracs {
        let mut a3 = atom("Na", cell.cartesian(f));
        a3.charge = 1;
        atoms.push(a3);
    }
    for f in cl_fracs {
        let mut a3 = atom("Cl", cell.cartesian(f));
        a3.charge = -1;
        atoms.push(a3);
    }
    Structure {
        name: "NaCl".into(),
        display_formula: Some("Na₄Cl₄".into()),
        space_group: Some("Fm3̄m (#225)".into()),
        atoms,
        bonds: Vec::new(),
        cell: Some(cell),
        notes: vec!["Rock-salt conventional cubic cell, a = 5.640 Å.".into()],
        crossings: None,
        slab: false,
        constraints: Vec::new(),
    }
}

fn preset_silicon() -> Structure {
    let a = 5.431;
    let cell = Lattice {
        vectors: [[a, 0.0, 0.0], [0.0, a, 0.0], [0.0, 0.0, a]],
    };
    let fracs = [
        [0.0, 0.0, 0.0],
        [0.0, 0.5, 0.5],
        [0.5, 0.0, 0.5],
        [0.5, 0.5, 0.0],
        [0.25, 0.25, 0.25],
        [0.25, 0.75, 0.75],
        [0.75, 0.25, 0.75],
        [0.75, 0.75, 0.25],
    ];
    let atoms = fracs
        .into_iter()
        .map(|f| atom("Si", cell.cartesian(f)))
        .collect();
    Structure {
        name: "Silicon".into(),
        display_formula: Some("Si₈".into()),
        space_group: Some("Fd3̄m (#227)".into()),
        atoms,
        bonds: Vec::new(),
        cell: Some(cell),
        notes: vec!["Diamond-cubic Silicon conventional cell, a = 5.431 Å.".into()],
        crossings: None,
        slab: false,
        constraints: Vec::new(),
    }
}

fn preset_tio2() -> Structure {
    let a = 4.594;
    let c = 2.959;
    let cell = Lattice {
        vectors: [[a, 0.0, 0.0], [0.0, a, 0.0], [0.0, 0.0, c]],
    };
    let u = 0.305;
    let ti = [[0.0, 0.0, 0.0], [0.5, 0.5, 0.5]];
    let o = [
        [u, u, 0.0],
        [1.0 - u, 1.0 - u, 0.0],
        [0.5 + u, 0.5 - u, 0.5],
        [0.5 - u, 0.5 + u, 0.5],
    ];
    let mut atoms = Vec::with_capacity(6);
    for f in ti {
        atoms.push(atom("Ti", cell.cartesian(f)));
    }
    for f in o {
        atoms.push(atom("O", cell.cartesian(f)));
    }
    Structure {
        name: "TiO₂ Rutile".into(),
        display_formula: Some("Ti₂O₄".into()),
        space_group: Some("P4₂/mnm (#136)".into()),
        atoms,
        bonds: Vec::new(),
        cell: Some(cell),
        notes: vec!["Tetragonal rutile cell, a = 4.594 Å, c = 2.959 Å.".into()],
        crossings: None,
        slab: false,
        constraints: Vec::new(),
    }
}

fn preset_perovskite() -> Structure {
    let a = 6.29;
    let cell = Lattice {
        vectors: [[a, 0.0, 0.0], [0.0, a, 0.0], [0.0, 0.0, a]],
    };
    let atoms = vec![
        atom("Cs", cell.cartesian([0.0, 0.0, 0.0])),
        atom("Pb", cell.cartesian([0.5, 0.5, 0.5])),
        atom("I", cell.cartesian([0.5, 0.5, 0.0])),
        atom("I", cell.cartesian([0.5, 0.0, 0.5])),
        atom("I", cell.cartesian([0.0, 0.5, 0.5])),
    ];
    Structure {
        name: "CsPbI₃ Perovskite".into(),
        display_formula: Some("CsPbI₃".into()),
        space_group: Some("Pm3̄m (#221)".into()),
        atoms,
        bonds: Vec::new(),
        cell: Some(cell),
        notes: vec!["Cubic halide perovskite unit cell, a = 6.290 Å.".into()],
        crossings: None,
        slab: false,
        constraints: Vec::new(),
    }
}

impl Preset {
    pub(in super::super) const PT111_CO_NAME: &str = "Pt(111) + CO";
    pub(in super::super) const PT111_CO_NOTE: &str =
        "3-layer Pt(111) slab with ~11 Å vacuum, bottom layer frozen, and atop CO adsorbate.";
}

fn preset_pt111_slab() -> Structure {
    let d_nn = 2.775;
    let a = 2.0 * d_nn;
    let c = 18.0;
    let cell = Lattice::from_parameters(a, a, c, 90.0, 90.0, 120.0).unwrap_or(Lattice {
        vectors: [[a, 0.0, 0.0], [-0.5 * a, 0.866_025 * a, 0.0], [0.0, 0.0, c]],
    });
    let dz = d_nn * (2.0_f64 / 3.0).sqrt();
    // FCC(111) ABC stacking in a 2×2 hexagonal cell (γ = 120°):
    // hollow site B = (1/3, 1/6) and C = (2/3, 1/3) yield uniform 2.7750 Å Pt–Pt spacing.
    let layer_offsets: [(f64, f64, f64, bool); 3] = [
        (0.0, 0.0, 2.0, true),
        (1.0 / 3.0, 1.0 / 6.0, 2.0 + dz, false),
        (2.0 / 3.0, 1.0 / 3.0, 2.0 + 2.0 * dz, false),
    ];
    let mut atoms = Vec::with_capacity(14);
    for (ox, oy, z, frozen) in layer_offsets {
        for ix in 0..2 {
            for iy in 0..2 {
                let fx = (ox + f64::from(ix) * 0.5).rem_euclid(1.0);
                let fy = (oy + f64::from(iy) * 0.5).rem_euclid(1.0);
                let xy = cell.cartesian([fx, fy, 0.0]);
                let mut a3 = atom("Pt", [xy[0], xy[1], z]);
                a3.frozen = frozen;
                atoms.push(a3);
            }
        }
    }
    if let Some(top_pt) = atoms.get(8).map(|a3| a3.xyz) {
        // Place CO slightly perturbed from equilibrium (Pt–C 1.91 Å, C≡O 1.19 Å)
        // so relaxation converges smoothly and monotonically to Pt–C 1.86 Å, C≡O 1.15 Å.
        for (el, dx, dz) in [("C", 0.04, 1.91), ("O", 0.07, 3.10)] {
            let mut site = atom(el, [top_pt[0] + dx, top_pt[1], top_pt[2] + dz]);
            site.adsorbate = true;
            atoms.push(site);
        }
    }
    let mut s = Structure {
        name: Preset::PT111_CO_NAME.into(),
        display_formula: Some("Pt₁₂(CO)".into()),
        space_group: Some("(111) slab".into()),
        atoms,
        bonds: Vec::new(),
        cell: Some(cell),
        notes: vec![Preset::PT111_CO_NOTE.into()],
        crossings: None,
        slab: true,
        constraints: Vec::new(),
    };
    s.detect_bonds();
    // Ensure atop CO is explicitly a triple bond (C≡O, ideal 1.15 Å).
    if let Some(co) = s
        .bonds
        .iter_mut()
        .find(|b| (b.a == 12 && b.b == 13) || (b.a == 13 && b.b == 12))
    {
        co.order = 3;
    }
    s
}
