//! 3D Polymer Builder (homopolymers, block copolymers, alternating copolymers,
//! and random copolymers with isotactic, syndiotactic, and atactic stereochemistry).

use super::structure::{Bond3, Structure};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MonomerKind {
    Polyethylene,
    Polypropylene,
    Polystyrene,
    Peg,
    Pvc,
    Ptfe,
    Pmma,
    Pdms,
}

impl MonomerKind {
    pub(super) const ALL: [Self; 8] = [
        Self::Polyethylene,
        Self::Polypropylene,
        Self::Polystyrene,
        Self::Peg,
        Self::Pvc,
        Self::Ptfe,
        Self::Pmma,
        Self::Pdms,
    ];

    pub(super) fn short_label(self) -> &'static str {
        match self {
            Self::Polyethylene => "PE",
            Self::Polypropylene => "PP",
            Self::Polystyrene => "PS",
            Self::Peg => "PEG",
            Self::Pvc => "PVC",
            Self::Ptfe => "PTFE",
            Self::Pmma => "PMMA",
            Self::Pdms => "PDMS",
        }
    }

    pub(super) fn full_name(self) -> &'static str {
        match self {
            Self::Polyethylene => "Polyethylene (PE)",
            Self::Polypropylene => "Polypropylene (PP)",
            Self::Polystyrene => "Polystyrene (PS)",
            Self::Peg => "Poly(ethylene glycol) (PEG)",
            Self::Pvc => "Poly(vinyl chloride) (PVC)",
            Self::Ptfe => "Polytetrafluoroethylene (PTFE)",
            Self::Pmma => "Poly(methyl methacrylate) (PMMA)",
            Self::Pdms => "Polydimethylsiloxane (PDMS)",
        }
    }
}

impl std::fmt::Display for MonomerKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.full_name())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PolymerArchitecture {
    #[default]
    Homo,
    Block,
    Alternating,
    Random,
}

impl PolymerArchitecture {
    pub(super) const ALL: [Self; 4] = [Self::Homo, Self::Block, Self::Alternating, Self::Random];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Homo => "Homo",
            Self::Block => "Block",
            Self::Alternating => "Alt",
            Self::Random => "Random",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PolymerTacticity {
    #[default]
    Isotactic,
    Syndiotactic,
    Atactic,
}

impl PolymerTacticity {
    pub(super) const ALL: [Self; 3] = [Self::Isotactic, Self::Syndiotactic, Self::Atactic];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Isotactic => "Iso",
            Self::Syndiotactic => "Syndio",
            Self::Atactic => "Atactic",
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct PolymerSpec {
    pub monomer_a: MonomerKind,
    pub monomer_b: MonomerKind,
    pub architecture: PolymerArchitecture,
    pub tacticity: PolymerTacticity,
    pub degree: usize,
    pub seed: u64,
}

impl Default for PolymerSpec {
    fn default() -> Self {
        Self {
            monomer_a: MonomerKind::Polypropylene,
            monomer_b: MonomerKind::Polystyrene,
            architecture: PolymerArchitecture::Homo,
            tacticity: PolymerTacticity::Syndiotactic,
            degree: 6,
            seed: 42,
        }
    }
}

fn lcg_next(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1);
    *state
}

/// Generates the monomer sequence for the chosen copolymer architecture.
pub(super) fn monomer_sequence(spec: &PolymerSpec) -> Vec<MonomerKind> {
    let n = spec.degree.clamp(2, 30);
    let mut seq = Vec::with_capacity(n);
    let mut rng = spec.seed.wrapping_add(1337);
    for i in 0..n {
        let kind = match spec.architecture {
            PolymerArchitecture::Homo => spec.monomer_a,
            PolymerArchitecture::Block => {
                if i < n / 2 {
                    spec.monomer_a
                } else {
                    spec.monomer_b
                }
            }
            PolymerArchitecture::Alternating => {
                if i % 2 == 0 {
                    spec.monomer_a
                } else {
                    spec.monomer_b
                }
            }
            PolymerArchitecture::Random => {
                if (lcg_next(&mut rng) >> 32).is_multiple_of(2) {
                    spec.monomer_a
                } else {
                    spec.monomer_b
                }
            }
        };
        seq.push(kind);
    }
    seq
}

/// Adds a methyl group (`-CH3`) attached to `parent` extending along `(dx, dy, dz)`.
fn add_methyl(s: &mut Structure, parent: usize, origin: [f64; 3], dir: [f64; 3], bond_len: f64) {
    let dlen = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2])
        .sqrt()
        .max(1e-6);
    let u = [dir[0] / dlen, dir[1] / dlen, dir[2] / dlen];
    let c_pos = [
        origin[0] + u[0] * bond_len,
        origin[1] + u[1] * bond_len,
        origin[2] + u[2] * bond_len,
    ];
    let c = s.add_atom("C", c_pos, Some(parent));
    // Build orthonormal basis around u for the 3 tetrahedral methyl hydrogens.
    let ref_v = if u[0].abs() < 0.8 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let e1_raw = [
        u[1] * ref_v[2] - u[2] * ref_v[1],
        u[2] * ref_v[0] - u[0] * ref_v[2],
        u[0] * ref_v[1] - u[1] * ref_v[0],
    ];
    let e1_len = (e1_raw[0] * e1_raw[0] + e1_raw[1] * e1_raw[1] + e1_raw[2] * e1_raw[2])
        .sqrt()
        .max(1e-6);
    let e1 = [e1_raw[0] / e1_len, e1_raw[1] / e1_len, e1_raw[2] / e1_len];
    let e2 = [
        u[1] * e1[2] - u[2] * e1[1],
        u[2] * e1[0] - u[0] * e1[2],
        u[0] * e1[1] - u[1] * e1[0],
    ];
    let ch = 1.09_f64;
    let cos_t = 1.0 / 3.0;
    let sin_t = (8.0_f64 / 9.0).sqrt();
    for k in 0..3 {
        let phi = (k as f64) * 2.0 * std::f64::consts::PI / 3.0;
        let hp = [
            c_pos[0] + ch * (cos_t * u[0] + sin_t * (phi.cos() * e1[0] + phi.sin() * e2[0])),
            c_pos[1] + ch * (cos_t * u[1] + sin_t * (phi.cos() * e1[1] + phi.sin() * e2[1])),
            c_pos[2] + ch * (cos_t * u[2] + sin_t * (phi.cos() * e1[2] + phi.sin() * e2[2])),
        ];
        s.add_atom("H", hp, Some(c));
    }
}

/// Adds a phenyl ring (`-C6H5`) extending along `dir` from `parent` (perpendicular to chain X axis).
fn add_phenyl(s: &mut Structure, parent: usize, origin: [f64; 3], dir: [f64; 3]) {
    let dlen = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2])
        .sqrt()
        .max(1e-6);
    let u = [dir[0] / dlen, dir[1] / dlen, dir[2] / dlen];
    // Put the benzene plane perpendicular to the polymer X backbone (along u and X-cross-u).
    let ref_v = [1.0, 0.0, 0.0];
    let e_raw = [
        u[1] * ref_v[2] - u[2] * ref_v[1],
        u[2] * ref_v[0] - u[0] * ref_v[2],
        u[0] * ref_v[1] - u[1] * ref_v[0],
    ];
    let elen = (e_raw[0] * e_raw[0] + e_raw[1] * e_raw[1] + e_raw[2] * e_raw[2]).sqrt();
    let e = if elen > 1e-4 {
        [e_raw[0] / elen, e_raw[1] / elen, e_raw[2] / elen]
    } else {
        [1.0, 0.0, 0.0]
    };

    let cc_attach = 1.51_f64;
    let r = 1.39_f64;
    let center = [
        origin[0] + u[0] * (cc_attach + r),
        origin[1] + u[1] * (cc_attach + r),
        origin[2] + u[2] * (cc_attach + r),
    ];
    let mut ring = Vec::with_capacity(6);
    for k in 0..6 {
        let ang = std::f64::consts::PI + (k as f64) * std::f64::consts::PI / 3.0;
        let pos = [
            center[0] + r * (ang.cos() * u[0] + ang.sin() * e[0]),
            center[1] + r * (ang.cos() * u[1] + ang.sin() * e[1]),
            center[2] + r * (ang.cos() * u[2] + ang.sin() * e[2]),
        ];
        let idx = s.add_atom("C", pos, (k == 0).then_some(parent));
        ring.push((idx, pos, ang));
    }
    for k in 0..6 {
        if let (Some(&(a, _, _)), Some(&(b, _, _))) = (ring.get(k), ring.get((k + 1) % 6)) {
            s.bonds.push(Bond3 { a, b, order: 4 });
        }
    }
    for &(idx, pos, ang) in ring.iter().skip(1) {
        let ch = 1.09_f64;
        let hp = [
            pos[0] + ch * (ang.cos() * u[0] + ang.sin() * e[0]),
            pos[1] + ch * (ang.cos() * u[1] + ang.sin() * e[1]),
            pos[2] + ch * (ang.cos() * u[2] + ang.sin() * e[2]),
        ];
        s.add_atom("H", hp, Some(idx));
    }
}

/// Adds a methyl ester group (`-C(=O)OCH3`) for PMMA.
fn add_methyl_ester(s: &mut Structure, parent: usize, origin: [f64; 3], dir: [f64; 3]) {
    let dlen = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2])
        .sqrt()
        .max(1e-6);
    let u = [dir[0] / dlen, dir[1] / dlen, dir[2] / dlen];
    let c_pos = [
        origin[0] + u[0] * 1.51,
        origin[1] + u[1] * 1.51,
        origin[2] + u[2] * 1.51,
    ];
    let c_carb = s.add_atom("C", c_pos, Some(parent));
    let o_dbl_pos = [
        c_pos[0] + u[0] * 0.62 + 1.06,
        c_pos[1] + u[1] * 0.62,
        c_pos[2] + u[2] * 0.62,
    ];
    let o_dbl = s.add_atom("O", o_dbl_pos, None);
    s.bonds.push(Bond3 {
        a: c_carb,
        b: o_dbl,
        order: 2,
    });
    let o_est_pos = [
        c_pos[0] + u[0] * 0.72 - 1.15,
        c_pos[1] + u[1] * 0.72,
        c_pos[2] + u[2] * 0.72,
    ];
    let o_est = s.add_atom("O", o_est_pos, Some(c_carb));
    add_methyl(s, o_est, o_est_pos, [u[0] - 0.3, u[1], u[2]], 1.43);
}

/// Builds a clean 3D all-trans zigzag polymer chain with terminal H caps.
pub(super) fn build_polymer_chain(spec: &PolymerSpec) -> Structure {
    let seq = monomer_sequence(spec);
    let mut s = Structure::empty();
    let title = match spec.architecture {
        PolymerArchitecture::Homo => format!("{}-{}", spec.monomer_a.short_label(), seq.len()),
        PolymerArchitecture::Block => format!(
            "{}-b-{} ({})",
            spec.monomer_a.short_label(),
            spec.monomer_b.short_label(),
            seq.len()
        ),
        PolymerArchitecture::Alternating => format!(
            "{}-alt-{} ({})",
            spec.monomer_a.short_label(),
            spec.monomer_b.short_label(),
            seq.len()
        ),
        PolymerArchitecture::Random => format!(
            "{}-ran-{} ({})",
            spec.monomer_a.short_label(),
            spec.monomer_b.short_label(),
            seq.len()
        ),
    };
    s.name = title;

    // Zigzag backbone steps in the XY plane (tetrahedral angle ~109.5°).
    let half_ang = (109.5_f64 * 0.5).to_radians();
    let mut x = 0.0_f64;
    let mut step_idx = 0_usize;
    let mut prev_backbone: Option<usize> = None;
    let mut first_backbone: Option<(usize, [f64; 3], f64)> = None;
    let mut rng = spec.seed.wrapping_add(9001);

    let mut push_backbone =
        |s: &mut Structure, el: &str, bond_len: f64| -> (usize, [f64; 3], f64) {
            let sign = if step_idx.is_multiple_of(2) {
                1.0
            } else {
                -1.0
            };
            if step_idx > 0 {
                x += bond_len * half_ang.sin();
            }
            let y = sign * 0.5 * bond_len * half_ang.cos();
            let pos = [x, y, 0.0];
            let idx = s.add_atom(el, pos, prev_backbone);
            if first_backbone.is_none() {
                first_backbone = Some((idx, pos, sign));
            }
            prev_backbone = Some(idx);
            step_idx += 1;
            (idx, pos, sign)
        };

    for (unit_idx, &monomer) in seq.iter().enumerate() {
        let z_stereo: f64 = match spec.tacticity {
            PolymerTacticity::Isotactic => 1.0,
            PolymerTacticity::Syndiotactic => {
                if unit_idx % 2 == 0 {
                    1.0
                } else {
                    -1.0
                }
            }
            PolymerTacticity::Atactic => {
                if (lcg_next(&mut rng) >> 32).is_multiple_of(2) {
                    1.0
                } else {
                    -1.0
                }
            }
        };

        match monomer {
            MonomerKind::Polyethylene => {
                for _ in 0..2 {
                    let (c, p, sy) = push_backbone(&mut s, "C", 1.54);
                    s.add_atom("H", [p[0], p[1] + sy * 0.63, 0.89], Some(c));
                    s.add_atom("H", [p[0], p[1] + sy * 0.63, -0.89], Some(c));
                }
            }
            MonomerKind::Polypropylene => {
                let (c1, p1, sy1) = push_backbone(&mut s, "C", 1.54);
                s.add_atom("H", [p1[0], p1[1] + sy1 * 0.63, 0.89], Some(c1));
                s.add_atom("H", [p1[0], p1[1] + sy1 * 0.63, -0.89], Some(c1));

                let (c2, p2, sy2) = push_backbone(&mut s, "C", 1.54);
                s.add_atom("H", [p2[0], p2[1] + sy2 * 0.63, -z_stereo * 0.89], Some(c2));
                add_methyl(&mut s, c2, p2, [0.0, sy2 * 0.58, z_stereo * 0.82], 1.54);
            }
            MonomerKind::Polystyrene => {
                let (c1, p1, sy1) = push_backbone(&mut s, "C", 1.54);
                s.add_atom("H", [p1[0], p1[1] + sy1 * 0.63, 0.89], Some(c1));
                s.add_atom("H", [p1[0], p1[1] + sy1 * 0.63, -0.89], Some(c1));

                let (c2, p2, sy2) = push_backbone(&mut s, "C", 1.54);
                s.add_atom("H", [p2[0], p2[1] + sy2 * 0.63, -z_stereo * 0.89], Some(c2));
                add_phenyl(&mut s, c2, p2, [0.0, sy2 * 0.58, z_stereo * 0.82]);
            }
            MonomerKind::Peg => {
                let (c1, p1, sy1) = push_backbone(&mut s, "C", 1.48);
                s.add_atom("H", [p1[0], p1[1] + sy1 * 0.63, 0.89], Some(c1));
                s.add_atom("H", [p1[0], p1[1] + sy1 * 0.63, -0.89], Some(c1));

                let (c2, p2, sy2) = push_backbone(&mut s, "C", 1.53);
                s.add_atom("H", [p2[0], p2[1] + sy2 * 0.63, 0.89], Some(c2));
                s.add_atom("H", [p2[0], p2[1] + sy2 * 0.63, -0.89], Some(c2));

                let _ = push_backbone(&mut s, "O", 1.43);
            }
            MonomerKind::Pvc => {
                let (c1, p1, sy1) = push_backbone(&mut s, "C", 1.54);
                s.add_atom("H", [p1[0], p1[1] + sy1 * 0.63, 0.89], Some(c1));
                s.add_atom("H", [p1[0], p1[1] + sy1 * 0.63, -0.89], Some(c1));

                let (c2, p2, sy2) = push_backbone(&mut s, "C", 1.54);
                s.add_atom("H", [p2[0], p2[1] + sy2 * 0.63, -z_stereo * 0.89], Some(c2));
                s.add_atom("Cl", [p2[0], p2[1] + sy2 * 1.03, z_stereo * 1.46], Some(c2));
            }
            MonomerKind::Ptfe => {
                for _ in 0..2 {
                    let (c, p, sy) = push_backbone(&mut s, "C", 1.54);
                    s.add_atom("F", [p[0], p[1] + sy * 0.78, 1.11], Some(c));
                    s.add_atom("F", [p[0], p[1] + sy * 0.78, -1.11], Some(c));
                }
            }
            MonomerKind::Pmma => {
                let (c1, p1, sy1) = push_backbone(&mut s, "C", 1.54);
                s.add_atom("H", [p1[0], p1[1] + sy1 * 0.63, 0.89], Some(c1));
                s.add_atom("H", [p1[0], p1[1] + sy1 * 0.63, -0.89], Some(c1));

                let (c2, p2, sy2) = push_backbone(&mut s, "C", 1.54);
                add_methyl(&mut s, c2, p2, [0.0, sy2 * 0.58, -z_stereo * 0.82], 1.54);
                add_methyl_ester(&mut s, c2, p2, [0.0, sy2 * 0.58, z_stereo * 0.82]);
            }
            MonomerKind::Pdms => {
                let (si, p1, sy1) = push_backbone(&mut s, "Si", 1.64);
                add_methyl(&mut s, si, p1, [0.0, sy1 * 0.58, 0.82], 1.87);
                add_methyl(&mut s, si, p1, [0.0, sy1 * 0.58, -0.82], 1.87);
                let _ = push_backbone(&mut s, "O", 1.64);
            }
        }
    }

    // Cap both ends of the polymer chain with terminal H atoms.
    if let Some((idx, pos, sy)) = first_backbone {
        let cap_len = if s.atoms.get(idx).is_some_and(|a| a.element == "Si") {
            1.48
        } else {
            1.09
        };
        s.add_atom(
            "H",
            [pos[0] - cap_len * 0.82, pos[1] - sy * cap_len * 0.57, 0.0],
            Some(idx),
        );
    }
    if let Some(last_idx) = prev_backbone
        && let Some(last_atom) = s.atoms.get(last_idx)
    {
        let pos = last_atom.xyz;
        let last_sy = if step_idx % 2 == 1 { 1.0 } else { -1.0 };
        let cap_len = if last_atom.element == "O" { 0.96 } else { 1.09 };
        s.add_atom(
            "H",
            [
                pos[0] + cap_len * 0.82,
                pos[1] - last_sy * cap_len * 0.57,
                0.0,
            ],
            Some(last_idx),
        );
    }

    s.center_in_cell_or_origin();
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::studio3d::structure::{Lattice, Preset};

    #[test]
    fn polymer_builder_generates_valid_homo_block_and_random_chains() {
        for monomer in MonomerKind::ALL {
            let spec = PolymerSpec {
                monomer_a: monomer,
                degree: 4,
                architecture: PolymerArchitecture::Homo,
                ..PolymerSpec::default()
            };
            let chain = build_polymer_chain(&spec);
            assert!(
                chain.atoms.len() >= 10,
                "{monomer:?} chain too small: {}",
                chain.atoms.len()
            );
            assert!(
                chain.bonds.len() + 1 >= chain.atoms.len(),
                "{monomer:?} chain should be connected"
            );
        }

        // Check block copolymer has both Cl (PVC) and Si (PDMS) atoms.
        let block = build_polymer_chain(&PolymerSpec {
            monomer_a: MonomerKind::Pvc,
            monomer_b: MonomerKind::Pdms,
            architecture: PolymerArchitecture::Block,
            tacticity: PolymerTacticity::Syndiotactic,
            degree: 4,
            seed: 7,
        });
        assert!(block.atoms.iter().any(|a| a.element == "Cl"));
        assert!(block.atoms.iter().any(|a| a.element == "Si"));
    }

    #[test]
    fn crystal_utilities_strain_dedupe_hex_ortho_primitive_and_shell() {
        // 1. Strain & duplicate removal on NaCl (FCC conventional)
        let mut nacl = Structure::preset(Preset::NaCl);
        let orig_vol = nacl.cell.expect("cell").volume();
        nacl.apply_cell_strain(10.0, 10.0, 10.0, 0.0)
            .expect("strain");
        let strained_vol = nacl.cell.expect("cell").volume();
        assert!((strained_vol / orig_vol - 1.331).abs() < 1e-3);

        // Add an overlapping duplicate atom and confirm removal restores exact count.
        let count_before = nacl.atoms.len();
        let dup_xyz = nacl.atoms.first().expect("atom 0").xyz;
        nacl.add_atom("Na", [dup_xyz[0] + 0.05, dup_xyz[1], dup_xyz[2]], None);
        assert_eq!(nacl.remove_duplicate_atoms(0.25), 1);
        assert_eq!(nacl.atoms.len(), count_before);

        // 2. Primitive <-> Conventional round trip on FCC NaCl
        let prim_msg = nacl.convert_to_primitive_cell().expect("to primitive");
        assert!(prim_msg.contains("FCC"));
        assert_eq!(nacl.atoms.len(), 2);
        let conv_msg = nacl
            .convert_to_conventional_cell()
            .expect("back to conventional");
        assert!(conv_msg.contains("Conventional FCC"));
        assert_eq!(nacl.atoms.len(), 8);

        // 3. Hexagonal -> Orthorhombic transform
        let mut hex = Structure::empty();
        let a = 3.0_f64;
        let cell = Lattice {
            vectors: [
                [a, 0.0, 0.0],
                [-0.5 * a, 0.5 * 3.0_f64.sqrt() * a, 0.0],
                [0.0, 0.0, 5.0],
            ],
        };
        hex.cell = Some(cell);
        hex.add_atom("C", [0.0, 0.0, 0.0], None);
        let n_ortho = hex.hexagonal_to_orthorhombic().expect("hex->ortho");
        assert_eq!(n_ortho, 2);
        let [_, _, _, _, _, gamma] = hex.cell.expect("ortho cell").parameters();
        assert!((gamma - 90.0).abs() < 1e-3);

        // 4. Spherical solvent shell extraction keeps whole water molecules intact
        let mut box_h2o = Structure::empty();
        box_h2o.cell = Some(Lattice {
            vectors: [[8.0, 0.0, 0.0], [0.0, 8.0, 0.0], [0.0, 0.0, 8.0]],
        });
        let o = box_h2o.add_atom("O", [0.0, 0.0, 0.0], None);
        box_h2o.add_atom("H", [0.96, 0.0, 0.0], Some(o));
        box_h2o.add_atom("H", [-0.24, 0.93, 0.0], Some(o));
        let extracted = box_h2o
            .extract_spherical_shell([0.0, 0.0, 0.0], 2.0, true)
            .expect("shell");
        assert_eq!(extracted, 3);
        assert!(box_h2o.cell.is_none());
    }

    #[test]
    fn strain_preserves_authored_bonds_and_rejects_nan() {
        let mut benzene = Structure::preset(Preset::Benzene);
        benzene.enable_default_cell();
        let authored_orders: Vec<(usize, usize, u8)> =
            benzene.bonds.iter().map(|b| (b.a, b.b, b.order)).collect();
        assert!(authored_orders.iter().any(|b| b.2 > 1));

        // NaN strain must be rejected without mutating the cell.
        assert!(benzene.apply_cell_strain(f64::NAN, 0.0, 0.0, 0.0).is_err());
        assert!(benzene.cell.expect("cell intact").volume().is_finite());

        // Zero / valid strain must keep authored bond orders intact.
        benzene
            .apply_cell_strain(0.0, 0.0, 0.0, 0.0)
            .expect("zero strain");
        let after_orders: Vec<(usize, usize, u8)> =
            benzene.bonds.iter().map(|b| (b.a, b.b, b.order)).collect();
        assert_eq!(authored_orders, after_orders);
    }

    #[test]
    fn dedupe_remaps_constraints_and_shell_keeps_long_chain_and_large_rutile_sphere() {
        // 1. Removing a duplicate before constrained atoms remaps constraint indices.
        let mut s = Structure::preset(Preset::Ethanol);
        let p0 = s.atoms[0].xyz;
        s.atoms.insert(1, s.atoms[0].clone());
        s.atoms[1].xyz = [p0[0] + 0.05, p0[1], p0[2]];
        assert!(s.toggle_internal_freeze(&[2, 3]));
        assert_eq!(s.remove_duplicate_atoms(0.25), 1);
        assert_eq!(s.constraints.len(), 1);
        assert_eq!(s.constraints[0].atoms, vec![1, 2]);

        // 2. Whole-molecule spherical shell keeps an entire long PE chain (extending > 10 Å past R).
        let mut chain = build_polymer_chain(&PolymerSpec {
            monomer_a: MonomerKind::Peg,
            architecture: PolymerArchitecture::Homo,
            degree: 10,
            ..PolymerSpec::default()
        });
        let full_count = chain.atoms.len();
        chain.enable_default_cell();
        let end_xyz = chain.atoms[0].xyz;
        let extracted = chain
            .extract_spherical_shell(end_xyz, 2.0, true)
            .expect("whole PE chain shell");
        assert_eq!(extracted, full_count);

        // 3. Large spherical shell on rutile (c = 2.959 Å) reaches beyond 3 unit cells along c.
        let mut rutile = Structure::preset(Preset::TiO2Rutile);
        let _ = rutile
            .extract_spherical_shell([0.0, 0.0, 0.0], 12.0, false)
            .expect("12 Å rutile shell");
        let max_z = rutile
            .atoms
            .iter()
            .map(|a| a.xyz[2].abs())
            .fold(0.0_f64, f64::max);
        assert!(
            max_z > 10.5,
            "rutile 12 Å shell must exceed 3*c (~8.9 Å), got max |z| = {max_z:.2}"
        );

        // 4. Primitive -> Conventional conversion keeps Si-Si bonds even with 0 duplicates removed.
        let mut si = Structure::preset(Preset::Silicon);
        si.convert_to_primitive_cell().expect("si primitive");
        si.convert_to_conventional_cell().expect("si conventional");
        assert!(
            !si.bonds.is_empty(),
            "conventional Si must retain Si-Si bonds"
        );
    }

    #[test]
    fn isotactic_polystyrene_rings_do_not_overlap() {
        let ps = build_polymer_chain(&PolymerSpec {
            monomer_a: MonomerKind::Polystyrene,
            architecture: PolymerArchitecture::Homo,
            tacticity: PolymerTacticity::Isotactic,
            degree: 4,
            ..PolymerSpec::default()
        });
        let bonded: std::collections::HashSet<(usize, usize)> = ps
            .bonds
            .iter()
            .map(|b| (b.a.min(b.b), b.a.max(b.b)))
            .collect();
        let mut min_nonbonded = f64::INFINITY;
        for i in 0..ps.atoms.len() {
            for j in (i + 1)..ps.atoms.len() {
                if bonded.contains(&(i, j)) {
                    continue;
                }
                let a = ps.atoms[i].xyz;
                let b = ps.atoms[j].xyz;
                let d =
                    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt();
                min_nonbonded = min_nonbonded.min(d);
            }
        }
        assert!(
            min_nonbonded > 1.5,
            "isotactic PS non-bonded atoms should not overlap, got min distance {min_nonbonded:.3} Å"
        );
    }
}
