//! 3D molecular and periodic structure state, lattice math, supercells, Miller
//! slabs, coordination polyhedra, fragment builder, internal-coordinate editing,
//! Unicode chemical formulas, presets, and round-trip conversion with ReShiki `Document`.
use reshiki::document::{Document, Point as World};
use reshiki::models3d::{self, Cell, Crossing, Display, ForceField, Model3d, Placed};
use reshiki::qcdata::Frame;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// Maximum atoms allowed when baking a supercell or slab in the POC.
pub(super) const MAX_STUDIO_ATOMS: usize = 2_000;
pub(super) const CLEAVE_CONSTRAINT_NOTICE: &str =
    "Cleared internal freezes and scans because cleaving changed the slab sites.";

/// Elements shown in the Periodic Table picker popover.
pub(super) const PERIODIC_PICKER_ROWS: [&[&str]; 5] = [
    &["H", "Li", "Be", "B", "C", "N", "O", "F"],
    &["Na", "Mg", "Al", "Si", "P", "S", "Cl", "K"],
    &["Ca", "Ti", "Cr", "Mn", "Fe", "Co", "Ni", "Cu"],
    &["Zn", "Br", "Ru", "Rh", "Pd", "Ag", "I", "Cs"],
    &["Ir", "Pt", "Au", "Pb"],
];

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Atom3 {
    pub element: String,
    pub xyz: [f64; 3],
    pub charge: i8,
    /// Original 2D drawing atom ID when opened from a ReShiki document.
    pub source: Option<u64>,
    pub label: String,
    /// Frozen constraint flag (exported as VASP `F F F`, Gaussian `-1`, ORCA Constraints).
    pub frozen: bool,
    /// Initial atomic magnetic moment (μB) for spin-polarized DFT (VASP `MAGMOM`).
    #[serde(default)]
    pub magmom: f32,
    /// Optional explicit mass number (e.g. `2` for Deuterium, `13` for 13C).
    #[serde(default)]
    pub isotope: Option<u16>,
}

fn drawing_isotope(atom: &reshiki::document::Atom) -> Option<u16> {
    u16::try_from(atom.isotope).ok().filter(|&mass| mass != 0)
}

/// Internal coordinate freeze or 1D relaxed PES scan (Gaussian ModRedundant / ORCA Scan).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct InternalConstraint {
    /// 2 atoms = Bond (Å), 3 = Angle (°), 4 = Dihedral (°).
    pub atoms: Vec<usize>,
    /// `None` = freeze coordinate; `Some((n_steps, step_size))` = 1D relaxed scan.
    pub scan: Option<(u16, f64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Bond3 {
    pub a: usize,
    pub b: usize,
    pub order: u8,
}

impl Bond3 {
    pub(super) fn normalized(a: usize, b: usize, order: u8) -> Self {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        Self {
            a: lo,
            b: hi,
            order: order.clamp(1, 3),
        }
    }

    pub(super) fn connects(self, a: usize, b: usize) -> bool {
        (self.a == a && self.b == b) || (self.a == b && self.b == a)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Lattice {
    /// Lattice vectors a, b, c in Ångström.
    pub vectors: [[f64; 3]; 3],
}

impl Lattice {
    pub(super) fn from_cell(cell: &Cell) -> Self {
        Self {
            vectors: cell.vectors.map(|v| v.map(f64::from)),
        }
    }

    pub(super) fn to_cell(self, crossing: Vec<Crossing>) -> Cell {
        Cell {
            vectors: self.vectors.map(|v| v.map(|c| c as f32)),
            crossing,
        }
    }

    pub(super) fn from_parameters(
        a: f64,
        b: f64,
        c: f64,
        alpha_deg: f64,
        beta_deg: f64,
        gamma_deg: f64,
    ) -> Option<Self> {
        if ![a, b, c, alpha_deg, beta_deg, gamma_deg]
            .iter()
            .all(|v| v.is_finite())
        {
            return None;
        }
        if a <= 0.5 || b <= 0.5 || c <= 0.5 {
            return None;
        }
        if !(20.0..=160.0).contains(&alpha_deg)
            || !(20.0..=160.0).contains(&beta_deg)
            || !(20.0..=160.0).contains(&gamma_deg)
        {
            return None;
        }
        let alpha = alpha_deg.to_radians();
        let beta = beta_deg.to_radians();
        let gamma = gamma_deg.to_radians();
        let cos_a = alpha.cos();
        let cos_b = beta.cos();
        let cos_g = gamma.cos();
        let sin_g = gamma.sin();
        if sin_g.abs() < 1e-6 {
            return None;
        }
        let va = [a, 0.0, 0.0];
        let vb = [b * cos_g, b * sin_g, 0.0];
        let cx = c * cos_b;
        let cy = c * (cos_a - cos_b * cos_g) / sin_g;
        let cz_sq = c * c - cx * cx - cy * cy;
        if cz_sq <= 1e-6 {
            return None;
        }
        let vc = [cx, cy, cz_sq.sqrt()];
        Some(Self {
            vectors: [va, vb, vc],
        })
    }

    pub(super) fn parameters(&self) -> [f64; 6] {
        let [va, vb, vc] = self.vectors;
        let a = len3(va);
        let b = len3(vb);
        let c = len3(vc);
        let angle = |u: [f64; 3], v: [f64; 3], lu: f64, lv: f64| -> f64 {
            if lu <= 1e-9 || lv <= 1e-9 {
                return 90.0;
            }
            (dot3(u, v) / (lu * lv))
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees()
        };
        [
            a,
            b,
            c,
            angle(vb, vc, b, c),
            angle(va, vc, a, c),
            angle(va, vb, a, b),
        ]
    }

    pub(super) fn volume(&self) -> f64 {
        let [a, b, c] = self.vectors;
        dot3(a, cross3(b, c)).abs()
    }

    pub(super) fn cartesian(&self, frac: [f64; 3]) -> [f64; 3] {
        let [a, b, c] = self.vectors;
        [
            a[0] * frac[0] + b[0] * frac[1] + c[0] * frac[2],
            a[1] * frac[0] + b[1] * frac[1] + c[1] * frac[2],
            a[2] * frac[0] + b[2] * frac[1] + c[2] * frac[2],
        ]
    }

    pub(super) fn fractional(&self, cart: [f64; 3]) -> Option<[f64; 3]> {
        let [a, b, c] = self.vectors;
        let signed_vol = dot3(a, cross3(b, c));
        if !signed_vol.is_finite() || signed_vol.abs() < 1e-9 {
            return None;
        }
        let inv = 1.0 / signed_vol;
        Some([
            dot3(cart, cross3(b, c)) * inv,
            dot3(cart, cross3(c, a)) * inv,
            dot3(cart, cross3(a, b)) * inv,
        ])
    }

    pub(super) fn reciprocal(&self) -> Option<[[f64; 3]; 3]> {
        let [a, b, c] = self.vectors;
        let signed_vol = dot3(a, cross3(b, c));
        if !signed_vol.is_finite() || signed_vol.abs() < 1e-9 {
            return None;
        }
        let factor = std::f64::consts::TAU / signed_vol;
        Some([
            scale3(cross3(b, c), factor),
            scale3(cross3(c, a), factor),
            scale3(cross3(a, b), factor),
        ])
    }

    pub(super) fn center(&self) -> [f64; 3] {
        self.cartesian([0.5, 0.5, 0.5])
    }

    pub(super) fn scaled(&self, repeat: [u8; 3]) -> Self {
        Self {
            vectors: [
                scale3(self.vectors[0], f64::from(repeat[0].max(1))),
                scale3(self.vectors[1], f64::from(repeat[1].max(1))),
                scale3(self.vectors[2], f64::from(repeat[2].max(1))),
            ],
        }
    }

    /// Exact Wigner–Seitz minimum-image displacement vector for arbitrary triclinic,
    /// hexagonal, or heavily skewed lattices (reduces the basis before searching).
    pub(super) fn minimum_image(&self, p: [f64; 3], q: [f64; 3]) -> [f64; 3] {
        reshiki::materials3d::minimum_image_delta(self.vectors, sub3(q, p))
    }
}

#[cfg(test)]
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub(super) struct PeriodicBond {
    pub p1: [f64; 3],
    pub p2: [f64; 3],
    pub el1: String,
    pub el2: String,
}

#[derive(Debug, Clone)]
pub(super) struct Polyhedron {
    pub center_element: String,
    pub faces: Vec<[[f64; 3]; 3]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElementGeometry {
    Bare,
    Terminal,
    Linear,
    Bent,
    TrigonalPlanar,
    TrigonalPyramidal,
    Tetrahedral,
    SquarePlanar,
    TrigonalBipyramidal,
    Octahedral,
}

impl ElementGeometry {
    pub(super) fn default_for(symbol: &str) -> Self {
        Self::options_for(symbol)
            .first()
            .copied()
            .unwrap_or(Self::Bare)
    }

    pub(super) fn options_for(symbol: &str) -> &'static [Self] {
        match symbol {
            "C" => &[
                Self::Tetrahedral,
                Self::TrigonalPlanar,
                Self::Linear,
                Self::Bare,
            ],
            "N" => &[
                Self::TrigonalPyramidal,
                Self::TrigonalPlanar,
                Self::Tetrahedral,
                Self::Linear,
                Self::Bare,
            ],
            "O" => &[Self::Bent, Self::Terminal, Self::Bare],
            "S" | "Se" => &[Self::Bent, Self::Tetrahedral, Self::Octahedral, Self::Bare],
            "P" | "As" => &[
                Self::TrigonalPyramidal,
                Self::Tetrahedral,
                Self::TrigonalBipyramidal,
                Self::Bare,
            ],
            "B" | "Al" => &[Self::TrigonalPlanar, Self::Tetrahedral, Self::Bare],
            "Si" | "Ge" => &[Self::Tetrahedral, Self::Bare],
            "Be" | "Mg" => &[Self::Linear, Self::Tetrahedral, Self::Bare],
            "H" | "F" | "Cl" | "Br" | "I" => &[Self::Terminal, Self::Bare],
            _ => &[
                Self::Bare,
                Self::Octahedral,
                Self::SquarePlanar,
                Self::Tetrahedral,
            ],
        }
    }

    pub(super) fn short_label(self) -> &'static str {
        match self {
            Self::Bare => "Bare",
            Self::Terminal => "Term",
            Self::Linear => "Lin",
            Self::Bent => "Bent",
            Self::TrigonalPlanar => "Trig",
            Self::TrigonalPyramidal => "Pyr",
            Self::Tetrahedral => "Tet",
            Self::SquarePlanar => "SqPl",
            Self::TrigonalBipyramidal => "TBP",
            Self::Octahedral => "Oct",
        }
    }

    pub(super) fn full_label(self) -> &'static str {
        match self {
            Self::Bare => "Bare atom (no auto-H)",
            Self::Terminal => "Terminal (1 bond / =O)",
            Self::Linear => "Linear (sp, 180°)",
            Self::Bent => "Bent (sp³, 104.5°)",
            Self::TrigonalPlanar => "Trigonal planar (sp², 120°)",
            Self::TrigonalPyramidal => "Trigonal pyramidal (sp³, 107°)",
            Self::Tetrahedral => "Tetrahedral (sp³, 109.5°)",
            Self::SquarePlanar => "Square planar (90°)",
            Self::TrigonalBipyramidal => "Trigonal bipyramidal",
            Self::Octahedral => "Octahedral (90°)",
        }
    }

    pub(super) fn coordination(self) -> usize {
        match self {
            Self::Bare => 0,
            Self::Terminal => 1,
            Self::Linear | Self::Bent => 2,
            Self::TrigonalPlanar | Self::TrigonalPyramidal => 3,
            Self::Tetrahedral | Self::SquarePlanar => 4,
            Self::TrigonalBipyramidal => 5,
            Self::Octahedral => 6,
        }
    }

    /// Bond order used when attaching this element fragment to a parent atom.
    pub(super) fn attach_bond_order(self, symbol: &str) -> u8 {
        match (symbol, self) {
            ("O" | "S", Self::Terminal) => 2,
            _ => 1,
        }
    }

    /// Human-readable formula preview for what placing this fragment produces (e.g. `CH₄` / `−CH₃`).
    pub(super) fn fragment_preview(self, symbol: &str, attached: bool) -> String {
        let total = self.coordination();
        if total == 0 {
            return symbol.to_owned();
        }
        let bond_order = usize::from(self.attach_bond_order(symbol));
        let h_count = if attached {
            total.saturating_sub(bond_order)
        } else {
            total
        };
        let prefix = if attached {
            if bond_order == 2 { "=" } else { "−" }
        } else {
            ""
        };
        if symbol == "H" {
            return if attached {
                "−H".into()
            } else {
                "H₂".into()
            };
        }
        match h_count {
            0 => format!("{prefix}{symbol}"),
            1 => format!("{prefix}{symbol}H"),
            n => format!("{prefix}{symbol}H{}", to_subscript(n)),
        }
    }

    /// Unit bond vectors in local coordinates where `-X = [-1, 0, 0]` is the attachment axis
    /// (pointing back toward the parent atom). Returns the vectors for the **remaining**
    /// `coordination - 1` ligands when `attached == true`, or all `coordination` ligands
    /// when `attached == false`.
    fn local_ligand_dirs(self, attached: bool) -> Vec<[f64; 3]> {
        let norm = |v: [f64; 3]| -> [f64; 3] {
            let l = len3(v).max(1e-9);
            scale3(v, 1.0 / l)
        };
        match self {
            Self::Bare => Vec::new(),
            Self::Terminal => {
                if attached {
                    Vec::new()
                } else {
                    vec![[1.0, 0.0, 0.0]]
                }
            }
            Self::Linear => {
                if attached {
                    vec![[1.0, 0.0, 0.0]]
                } else {
                    vec![[-1.0, 0.0, 0.0], [1.0, 0.0, 0.0]]
                }
            }
            Self::Bent => {
                // 104.5° H–O–H / C–O–H angle.
                let theta = (180.0_f64 - 104.5).to_radians();
                let d1 = [theta.cos(), theta.sin(), 0.0];
                if attached {
                    vec![norm(d1)]
                } else {
                    vec![[-1.0, 0.0, 0.0], norm(d1)]
                }
            }
            Self::TrigonalPlanar => {
                let d1 = [0.5, 3.0_f64.sqrt() * 0.5, 0.0];
                let d2 = [0.5, -3.0_f64.sqrt() * 0.5, 0.0];
                if attached {
                    vec![norm(d1), norm(d2)]
                } else {
                    vec![[-1.0, 0.0, 0.0], norm(d1), norm(d2)]
                }
            }
            Self::TrigonalPyramidal => {
                // Exact symmetric 107.0° H–N–H pyramidal angles around [-1, 0, 0].
                let cos_theta = (107.0_f64).to_radians().cos(); // negative
                let c = -cos_theta;
                let s = (1.0 - c * c).max(0.0).sqrt();
                let cos_2a = (-c / (1.0 - c)).clamp(-1.0, 1.0);
                let a = 0.5 * cos_2a.acos();
                let d1 = norm([c, s * a.cos(), s * a.sin()]);
                let d2 = norm([c, s * a.cos(), -s * a.sin()]);
                if attached {
                    vec![d1, d2]
                } else {
                    vec![[-1.0, 0.0, 0.0], d1, d2]
                }
            }
            Self::Tetrahedral => {
                // Exact 109.4712° tetrahedral cone around [-1, 0, 0].
                let c = 1.0 / 3.0;
                let s = (8.0_f64 / 9.0).sqrt();
                let mut out = Vec::with_capacity(4);
                if !attached {
                    out.push([-1.0, 0.0, 0.0]);
                }
                for k in 0..3 {
                    let phi = f64::from(k) * std::f64::consts::TAU / 3.0;
                    out.push(norm([c, s * phi.cos(), s * phi.sin()]));
                }
                out
            }
            Self::SquarePlanar => {
                let mut out = Vec::with_capacity(4);
                if !attached {
                    out.push([-1.0, 0.0, 0.0]);
                }
                out.push([1.0, 0.0, 0.0]);
                out.push([0.0, 1.0, 0.0]);
                out.push([0.0, -1.0, 0.0]);
                out
            }
            Self::TrigonalBipyramidal => {
                let mut out = Vec::with_capacity(5);
                if !attached {
                    out.push([-1.0, 0.0, 0.0]);
                }
                out.push([1.0, 0.0, 0.0]);
                out.push([0.0, 1.0, 0.0]);
                out.push([0.0, -0.5, 3.0_f64.sqrt() * 0.5]);
                out.push([0.0, -0.5, -3.0_f64.sqrt() * 0.5]);
                out
            }
            Self::Octahedral => {
                let mut out = Vec::with_capacity(6);
                if !attached {
                    out.push([-1.0, 0.0, 0.0]);
                }
                out.push([1.0, 0.0, 0.0]);
                out.push([0.0, 1.0, 0.0]);
                out.push([0.0, -1.0, 0.0]);
                out.push([0.0, 0.0, 1.0]);
                out.push([0.0, 0.0, -1.0]);
                out
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) enum ElementPlacement {
    EmptySpace([f64; 3]),
    ReplaceHydrogen(usize),
    AttachToAtom(usize),
    AttachAtPos { parent: usize, pos: [f64; 3] },
    ReplaceAtomInPlace(usize),
}

#[derive(Debug, Clone, Copy)]
pub(super) struct RenderSceneOptions<'a> {
    pub coords_override: Option<&'a [[f64; 3]]>,
    pub cell_override: Option<Lattice>,
    pub rotation: [f32; 4],
    pub repeat: [u8; 3],
    pub copy_opacity: f32,
    pub show_cell: bool,
    pub show_hydrogens: bool,
    pub style: models3d::Style,
    pub look: models3d::Look,
    pub labels: models3d::Labels,
    pub perspective: f32,
    pub turning: bool,
    pub canvas_theme: reshiki::canvas_theme::CanvasTheme,
    pub color_theme: reshiki::canvas_theme::ColorTheme,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FragmentCategory {
    Groups,
    Rings,
    Ligands,
}

impl FragmentCategory {
    pub(super) const ALL: [Self; 3] = [Self::Groups, Self::Rings, Self::Ligands];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Groups => "Groups",
            Self::Rings => "Rings",
            Self::Ligands => "Ligands",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FragmentKind {
    // Functional groups
    Methyl,
    Hydroxyl,
    Amino,
    Carboxyl,
    Trifluoromethyl,
    Nitro,
    Aldehyde,
    Cyano,
    Methoxy,
    // Rings
    Phenyl,
    Cyclohexyl,
    Cyclopentyl,
    Pyridyl,
    Naphthyl,
    Indolyl,
    // Ligands / small molecules
    Carbonyl,
    Water,
    Ammonia,
    Cp,
    PMe3,
    Bipy,
}

impl FragmentKind {
    pub(super) const GROUPS: [Self; 9] = [
        Self::Methyl,
        Self::Hydroxyl,
        Self::Amino,
        Self::Carboxyl,
        Self::Trifluoromethyl,
        Self::Nitro,
        Self::Aldehyde,
        Self::Cyano,
        Self::Methoxy,
    ];

    pub(super) const RINGS: [Self; 6] = [
        Self::Phenyl,
        Self::Cyclohexyl,
        Self::Cyclopentyl,
        Self::Pyridyl,
        Self::Naphthyl,
        Self::Indolyl,
    ];

    pub(super) const LIGANDS: [Self; 6] = [
        Self::Carbonyl,
        Self::Water,
        Self::Ammonia,
        Self::Cp,
        Self::PMe3,
        Self::Bipy,
    ];

    pub(super) fn for_category(cat: FragmentCategory) -> &'static [Self] {
        match cat {
            FragmentCategory::Groups => &Self::GROUPS,
            FragmentCategory::Rings => &Self::RINGS,
            FragmentCategory::Ligands => &Self::LIGANDS,
        }
    }

    pub(super) fn category(self) -> FragmentCategory {
        match self {
            Self::Methyl
            | Self::Hydroxyl
            | Self::Amino
            | Self::Carboxyl
            | Self::Trifluoromethyl
            | Self::Nitro
            | Self::Aldehyde
            | Self::Cyano
            | Self::Methoxy => FragmentCategory::Groups,
            Self::Phenyl
            | Self::Cyclohexyl
            | Self::Cyclopentyl
            | Self::Pyridyl
            | Self::Naphthyl
            | Self::Indolyl => FragmentCategory::Rings,
            Self::Carbonyl | Self::Water | Self::Ammonia | Self::Cp | Self::PMe3 | Self::Bipy => {
                FragmentCategory::Ligands
            }
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Methyl => "−CH₃",
            Self::Hydroxyl => "−OH",
            Self::Amino => "−NH₂",
            Self::Carboxyl => "−COOH",
            Self::Trifluoromethyl => "−CF₃",
            Self::Nitro => "−NO₂",
            Self::Aldehyde => "−CHO",
            Self::Cyano => "−CN",
            Self::Methoxy => "−OCH₃",
            Self::Phenyl => "−Ph",
            Self::Cyclohexyl => "−Cy",
            Self::Cyclopentyl => "−cPent",
            Self::Pyridyl => "−Py",
            Self::Naphthyl => "−Naph",
            Self::Indolyl => "−Ind",
            Self::Carbonyl => "−CO",
            Self::Water => "H₂O",
            Self::Ammonia => "NH₃",
            Self::Cp => "η⁵-Cp",
            Self::PMe3 => "PMe₃",
            Self::Bipy => "bpy",
        }
    }

    pub(super) fn full_label(self) -> &'static str {
        match self {
            Self::Methyl => "Methyl (−CH₃)",
            Self::Hydroxyl => "Hydroxyl (−OH)",
            Self::Amino => "Amino (−NH₂)",
            Self::Carboxyl => "Carboxyl (−COOH)",
            Self::Trifluoromethyl => "Trifluoromethyl (−CF₃)",
            Self::Nitro => "Nitro (−NO₂)",
            Self::Aldehyde => "Aldehyde (−CHO)",
            Self::Cyano => "Cyano (−CN)",
            Self::Methoxy => "Methoxy (−OCH₃)",
            Self::Phenyl => "Phenyl (−Ph)",
            Self::Cyclohexyl => "Cyclohexyl (−C₆H₁₁)",
            Self::Cyclopentyl => "Cyclopentyl (−C₅H₉)",
            Self::Pyridyl => "4-Pyridyl (−C₅H₄N)",
            Self::Naphthyl => "2-Naphthyl (−C₁₀H₇)",
            Self::Indolyl => "3-Indolyl (−C₈H₆N)",
            Self::Carbonyl => "Carbonyl (−CO)",
            Self::Water => "Water (H₂O)",
            Self::Ammonia => "Ammonia (NH₃)",
            Self::Cp => "Cyclopentadienyl (Cp)",
            Self::PMe3 => "Trimethylphosphine (PMe₃)",
            Self::Bipy => "2,2'-Bipyridine (bpy)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdsorbateSite {
    Top,
    Bridge,
    Hollow,
}

impl AdsorbateSite {
    pub(super) const ALL: [Self; 3] = [Self::Top, Self::Bridge, Self::Hollow];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Bridge => "Bridge",
            Self::Hollow => "Hollow",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdsorbateKind {
    Co,
    H2o,
    Oh,
    O,
    H,
    Ooh,
    Nh3,
    Ch3,
}

impl AdsorbateKind {
    pub(super) const ALL: [Self; 8] = [
        Self::Co,
        Self::H2o,
        Self::Oh,
        Self::O,
        Self::H,
        Self::Ooh,
        Self::Nh3,
        Self::Ch3,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Co => "*CO",
            Self::H2o => "*H₂O",
            Self::Oh => "*OH",
            Self::O => "*O",
            Self::H => "*H",
            Self::Ooh => "*OOH",
            Self::Nh3 => "*NH₃",
            Self::Ch3 => "*CH₃",
        }
    }
}

impl std::fmt::Display for AdsorbateKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolventKind {
    Water,
    Methanol,
    Acetonitrile,
    Co2,
}

impl SolventKind {
    pub(super) const ALL: [Self; 4] = [Self::Water, Self::Methanol, Self::Acetonitrile, Self::Co2];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Water => "H₂O",
            Self::Methanol => "CH₃OH",
            Self::Acetonitrile => "CH₃CN",
            Self::Co2 => "CO₂",
        }
    }
}

impl std::fmt::Display for SolventKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// How an endpoint moves when editing an internal coordinate (Bond / Angle / Dihedral),
/// matching GaussView's Fixed / Translate Group / Translate Atom semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoordMoveMode {
    Fixed,
    Group,
    Atom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartSelectKind {
    Molecule,
    Group,
    Ligand,
    Ring,
    SameElement,
    Layer,
    LayersBelow,
    Adsorbate,
    Grow,
    Shrink,
    Invert,
}

impl SmartSelectKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Molecule => "Molecule",
            Self::Group => "Group",
            Self::Ligand => "Ligand",
            Self::Ring => "Ring",
            Self::SameElement => "Same el",
            Self::Layer => "Layer",
            Self::LayersBelow => "Layers below",
            Self::Adsorbate => "Adsorbate",
            Self::Grow => "Grow",
            Self::Shrink => "Shrink",
            Self::Invert => "Invert",
        }
    }
}

impl CoordMoveMode {
    pub(super) const ALL: [Self; 3] = [Self::Fixed, Self::Group, Self::Atom];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Fixed => "Hold",
            Self::Group => "Group",
            Self::Atom => "Atom",
        }
    }
}

/// An explicit crystal bond in Studio atom order. Multiple images of the
/// same pair (and an atom bonded to its own image) are distinct edges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(super) struct ImageBond {
    a: usize,
    b: usize,
    image: [i8; 3],
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Structure {
    pub name: String,
    pub display_formula: Option<String>,
    pub space_group: Option<String>,
    pub atoms: Vec<Atom3>,
    pub bonds: Vec<Bond3>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) crossings: Vec<ImageBond>,
    pub cell: Option<Lattice>,
    pub notes: Vec<String>,
    #[serde(default)]
    pub constraints: Vec<InternalConstraint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Benzene,
    Caffeine,
    Ferrocene,
    Ethanol,
    NaCl,
    Silicon,
    TiO2Rutile,
    CsPbI3Perovskite,
    Pt111Slab,
}

impl Preset {
    pub(super) const ALL: [Self; 9] = [
        Self::Benzene,
        Self::Caffeine,
        Self::Ferrocene,
        Self::Ethanol,
        Self::NaCl,
        Self::Silicon,
        Self::TiO2Rutile,
        Self::CsPbI3Perovskite,
        Self::Pt111Slab,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Benzene => "Benzene (C₆H₆)",
            Self::Caffeine => "Caffeine (C₈H₁₀N₄O₂)",
            Self::Ferrocene => "Ferrocene (Fe(C₅H₅)₂)",
            Self::Ethanol => "Ethanol (C₂H₆O)",
            Self::NaCl => "NaCl rock-salt (Fm3̄m)",
            Self::Silicon => "Silicon diamond (Fd3̄m)",
            Self::TiO2Rutile => "TiO₂ rutile (P4₂/mnm)",
            Self::CsPbI3Perovskite => "CsPbI₃ perovskite (Pm3̄m)",
            Self::Pt111Slab => "Pt(111) + CO slab",
        }
    }

    pub(super) fn is_periodic(self) -> bool {
        matches!(
            self,
            Self::NaCl
                | Self::Silicon
                | Self::TiO2Rutile
                | Self::CsPbI3Perovskite
                | Self::Pt111Slab
        )
    }
}

impl std::fmt::Display for Preset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

impl Structure {
    /// Blank standalone 3D workspace ready for building from scratch or loading a preset.
    pub(super) fn empty() -> Self {
        Self {
            name: "Untitled 3D".into(),
            display_formula: None,
            space_group: None,
            atoms: Vec::new(),
            bonds: Vec::new(),
            cell: None,
            notes: Vec::new(),
            crossings: Vec::new(),
            constraints: Vec::new(),
        }
    }

    pub(super) fn preset(preset: Preset) -> Self {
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
        };
        if s.bonds.is_empty() {
            s.detect_bonds();
        } else {
            s.normalize_bonds();
        }
        s
    }

    /// Canonicalize stored bond endpoints (`a < b`), drop invalid/self-loop entries,
    /// and deduplicate repeated pairs.
    pub(super) fn normalize_bonds(&mut self) {
        let n = self.atoms.len();
        let mut seen = std::collections::HashSet::with_capacity(self.bonds.len());
        let mut normalized = Vec::with_capacity(self.bonds.len());
        for bond in &self.bonds {
            if bond.a == bond.b || bond.a >= n || bond.b >= n {
                continue;
            }
            let canon = Bond3::normalized(bond.a, bond.b, bond.order);
            if seen.insert((canon.a, canon.b)) {
                normalized.push(canon);
            }
        }
        self.bonds = normalized;
        let mut images = std::collections::HashSet::new();
        self.crossings.retain(|edge| {
            self.cell.is_some()
                && edge.a < n
                && edge.b < n
                && edge.image != [0; 3]
                && edge.image.iter().all(|v| (-3..=3).contains(v))
                && images.insert(*edge)
        });
    }

    /// Detect whether this periodic structure is a surface slab with a vacuum gap along `c`.
    pub(super) fn is_slab(&self) -> bool {
        let Some(cell) = self.cell else {
            return false;
        };
        let c_len = len3(cell.vectors[2]);
        if c_len < 10.0 || self.atoms.is_empty() {
            return false;
        }
        let mut fz_min = f64::INFINITY;
        let mut fz_max = f64::NEG_INFINITY;
        for atom in &self.atoms {
            if let Some(f) = cell.fractional(atom.xyz) {
                let w = f[2].rem_euclid(1.0);
                fz_min = fz_min.min(w);
                fz_max = fz_max.max(w);
            }
        }
        let span_ang = (fz_max - fz_min) * c_len;
        c_len - span_ang >= 5.5
    }

    /// Whether a selected atom can accept a substituent (e.g., terminal carbonyl =O cannot).
    pub(super) fn can_attach_fragment_to(&self, idx: usize) -> bool {
        let Some(atom) = self.atoms.get(idx) else {
            return true;
        };
        if atom.element == "H" {
            return true;
        }
        let bond_order_sum: i32 = self
            .bonds
            .iter()
            .filter(|b| b.a == idx || b.b == idx)
            .map(|b| i32::from(b.order))
            .sum();
        let max_valence: i32 = match atom.element.as_str() {
            "O" | "S" => 2,
            "F" | "Cl" | "Br" | "I" => 1,
            "N" => 3,
            "C" | "Si" => 4,
            _ => 8,
        };
        bond_order_sum < max_valence
    }

    pub(super) fn from_document_model(doc: &Document, model_index: usize) -> Option<Self> {
        let model = doc.models.get(model_index)?;
        let positions = model.frame_positions();
        let sources = model.frame_sources();
        if positions.is_empty() {
            return None;
        }

        let total_slots = model.atoms.len() + model.hydrogens.len();
        let mut slot_symbols: Vec<String> = Vec::with_capacity(total_slots);
        let mut slot_charges: Vec<i8> = Vec::with_capacity(total_slots);
        let mut slot_labels: Vec<String> = Vec::with_capacity(total_slots);
        let geom_sources = model.geometry_sources();

        for (i, placed) in model.atoms.iter().enumerate() {
            let source_id = geom_sources.get(i).copied().flatten();
            let doc_atom = source_id.and_then(|id| doc.atom(id));
            let symbol = model
                .generated
                .as_ref()
                .and_then(|g| g.elements.get(i))
                .cloned()
                .or_else(|| doc_atom.map(|a| a.element.clone()))
                .unwrap_or_else(|| "C".into());
            let charge = doc_atom.map(|a| a.charge.clamp(-8, 8) as i8).unwrap_or(0);
            let label = model
                .sites
                .iter()
                .find(|s| s.id == placed.id)
                .map(|s| s.label.clone())
                .unwrap_or_default();
            slot_symbols.push(symbol);
            slot_charges.push(charge);
            slot_labels.push(label);
        }
        for _ in &model.hydrogens {
            slot_symbols.push("H".into());
            slot_charges.push(0);
            slot_labels.push(String::new());
        }

        let mut atoms = Vec::with_capacity(positions.len());
        let mut slot_to_frame: Vec<Option<usize>> = vec![None; total_slots];
        for (frame_idx, pos) in positions.iter().enumerate() {
            let slot_idx = model
                .frame_atom_order
                .get(frame_idx)
                .copied()
                .unwrap_or(frame_idx);
            if let Some(entry) = slot_to_frame.get_mut(slot_idx) {
                *entry = Some(frame_idx);
            }
            let element = slot_symbols
                .get(slot_idx)
                .cloned()
                .unwrap_or_else(|| "C".into());
            let charge = slot_charges.get(slot_idx).copied().unwrap_or(0);
            let label = slot_labels.get(slot_idx).cloned().unwrap_or_default();
            let source = sources.get(frame_idx).copied().flatten();
            atoms.push(Atom3 {
                element,
                xyz: pos.map(f64::from),
                charge,
                source,
                label,
                frozen: false,
                magmom: 0.0,
                isotope: source.and_then(|id| doc.atom(id)).and_then(drawing_isotope),
            });
        }

        let mut bonds = Vec::new();
        let source_to_frame: BTreeMap<u64, usize> = atoms
            .iter()
            .enumerate()
            .filter_map(|(idx, atom)| atom.source.map(|id| (id, idx)))
            .collect();
        for bond in &doc.bonds {
            if let (Some(&a), Some(&b)) =
                (source_to_frame.get(&bond.a), source_to_frame.get(&bond.b))
                && a != b
            {
                let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                bonds.push(Bond3 {
                    a: lo,
                    b: hi,
                    order: bond.order.clamp(1, 3),
                });
            }
        }
        for (h_offset, h) in model.hydrogens.iter().enumerate() {
            let h_slot = model.atoms.len() + h_offset;
            let parent_slot = model.atoms.iter().position(|p| p.id == h.parent);
            if let (Some(p_slot), Some(h_frame)) =
                (parent_slot, slot_to_frame.get(h_slot).copied().flatten())
                && let Some(p_frame) = slot_to_frame.get(p_slot).copied().flatten()
                && p_frame != h_frame
            {
                let (lo, hi) = if p_frame < h_frame {
                    (p_frame, h_frame)
                } else {
                    (h_frame, p_frame)
                };
                bonds.push(Bond3 {
                    a: lo,
                    b: hi,
                    order: 1,
                });
            }
        }

        let cell = model.cell.as_ref().map(Lattice::from_cell);
        let crossings = model
            .cell
            .iter()
            .flat_map(|cell| &cell.crossing)
            .filter_map(|edge| {
                Some(ImageBond {
                    a: *source_to_frame.get(&edge.a)?,
                    b: *source_to_frame.get(&edge.b)?,
                    image: edge.image,
                })
            })
            .collect();
        let preserved_name = model
            .notes
            .iter()
            .find_map(|n| n.strip_prefix("studio_name:"))
            .map(str::to_owned);
        let mut s = Self {
            name: preserved_name.unwrap_or_default(),
            display_formula: None,
            space_group: cell.map(|_| "P1".into()),
            atoms,
            bonds,
            cell,
            notes: model.notes.clone(),
            crossings,
            constraints: Vec::new(),
        };
        if s.name.is_empty() {
            s.name = if s.cell.is_some() {
                format!("{} crystal", s.formula_unicode())
            } else {
                s.formula_unicode()
            };
        }
        if s.bonds.is_empty() && s.crossings.is_empty() && s.atoms.len() > 1 {
            s.detect_bonds();
        }
        Some(s)
    }

    pub(super) fn from_document_2d(doc: &Document, atom_ids: &[u64]) -> Option<Self> {
        let selected: Vec<&reshiki::document::Atom> = doc
            .atoms
            .iter()
            .filter(|a| atom_ids.contains(&a.id))
            .collect();
        if selected.is_empty() {
            return None;
        }
        let n = selected.len() as f64;
        let cx = selected
            .iter()
            .map(|a| f64::from(a.position.x))
            .sum::<f64>()
            / n;
        let cy = selected
            .iter()
            .map(|a| f64::from(a.position.y))
            .sum::<f64>()
            / n;
        let scale = 1.50 / f64::from(doc.drawing_style.bond_length_world.max(10.0));
        let mut id_to_idx = BTreeMap::new();
        let mut atoms = Vec::with_capacity(selected.len());
        for (idx, atom) in selected.iter().enumerate() {
            id_to_idx.insert(atom.id, idx);
            let z = if idx % 2 == 0 { 0.04 } else { -0.04 };
            atoms.push(Atom3 {
                element: clean_element(&atom.element),
                xyz: [
                    (f64::from(atom.position.x) - cx) * scale,
                    -(f64::from(atom.position.y) - cy) * scale,
                    z,
                ],
                charge: atom.charge.clamp(-8, 8) as i8,
                source: Some(atom.id),
                label: String::new(),
                frozen: false,
                magmom: 0.0,
                isotope: drawing_isotope(atom),
            });
        }
        let mut bonds = Vec::new();
        for bond in &doc.bonds {
            if let (Some(&a), Some(&b)) = (id_to_idx.get(&bond.a), id_to_idx.get(&bond.b))
                && a != b
            {
                let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                bonds.push(Bond3 {
                    a: lo,
                    b: hi,
                    order: bond.order.clamp(1, 3),
                });
            }
        }
        let mut s = Self {
            name: String::new(),
            display_formula: None,
            space_group: None,
            atoms,
            bonds,
            cell: None,
            notes: vec!["Lifted from 2D drawing — run Optimize to relax 3D geometry.".into()],
            crossings: Vec::new(),
            constraints: Vec::new(),
        };
        s.name = s.formula_unicode();
        Some(s)
    }

    pub(super) fn center_of_mass(&self) -> [f64; 3] {
        if let Some(cell) = &self.cell {
            return cell.center();
        }
        if self.atoms.is_empty() {
            return [0.0; 3];
        }
        let n = self.atoms.len() as f64;
        let mut sum = [0.0; 3];
        for atom in &self.atoms {
            sum[0] += atom.xyz[0];
            sum[1] += atom.xyz[1];
            sum[2] += atom.xyz[2];
        }
        [sum[0] / n, sum[1] / n, sum[2] / n]
    }

    /// Publication-grade chemical formula with proper Unicode subscripts and conventional
    /// inorganic/cation-first ordering (e.g. `C₈H₁₀N₄O₂`, `CsPbI₃`, `Pt₁₂(CO)`).
    pub(super) fn formula_unicode(&self) -> String {
        if let Some(custom) = &self.display_formula {
            return custom.clone();
        }
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for atom in &self.atoms {
            *counts.entry(atom.element.as_str()).or_insert(0) += 1;
        }
        if counts.is_empty() {
            return "Empty".into();
        }
        let mut out = String::new();
        let push_sym = |out: &mut String, sym: &str, count: usize| {
            out.push_str(sym);
            if count > 1 {
                out.push_str(&to_subscript(count));
            }
        };
        // Organic (Hill system): C, then H, then alphabetical.
        if counts.contains_key("C") && self.cell.is_none() {
            if let Some(&c) = counts.get("C") {
                push_sym(&mut out, "C", c);
            }
            if let Some(&h) = counts.get("H") {
                push_sym(&mut out, "H", h);
            }
            for (sym, &count) in &counts {
                if *sym != "C" && *sym != "H" {
                    push_sym(&mut out, sym, count);
                }
            }
            return out;
        }
        // Inorganic / periodic: sort by approximate electronegativity (cations/metals first, anions last).
        let mut ordered: Vec<(&str, usize)> = counts.into_iter().collect();
        ordered.sort_by(|a, b| {
            element_electronegativity(a.0)
                .total_cmp(&element_electronegativity(b.0))
                .then_with(|| a.0.cmp(b.0))
        });
        for (sym, count) in ordered {
            push_sym(&mut out, sym, count);
        }
        out
    }

    pub(super) fn total_charge(&self) -> i32 {
        self.atoms.iter().map(|a| i32::from(a.charge)).sum()
    }

    pub(super) fn total_electrons(&self) -> i32 {
        let z_sum: i32 = self
            .atoms
            .iter()
            .map(|a| i32::from(element_info(&a.element).0))
            .sum();
        z_sum - self.total_charge()
    }

    pub(super) fn recommended_multiplicity(&self) -> u32 {
        if self.total_electrons() % 2 == 0 {
            1
        } else {
            2
        }
    }

    pub(super) fn frozen_count(&self) -> usize {
        self.atoms.iter().filter(|a| a.frozen).count()
    }

    pub(super) fn molar_mass(&self) -> f64 {
        self.atoms.iter().map(|a| element_mass(&a.element)).sum()
    }

    pub(super) fn density_g_cm3(&self) -> Option<f64> {
        let vol = self.cell.as_ref()?.volume();
        if vol <= 1e-6 {
            return None;
        }
        Some(self.molar_mass() * 1.660_539_066_6 / vol)
    }

    pub(super) fn detect_bonds(&mut self) {
        self.bonds.clear();
        self.crossings.clear();
        let n = self.atoms.len();
        for i in 0..n {
            let Some(ai) = self.atoms.get(i) else {
                continue;
            };
            for j in (i + 1)..n {
                let Some(aj) = self.atoms.get(j) else {
                    continue;
                };
                if should_skip_ionic_pair(&ai.element, &aj.element) {
                    continue;
                }
                let dist = self.distance_between(ai.xyz, aj.xyz);
                let max_bond = pair_bond_cutoff(&ai.element, &aj.element);
                if dist > 0.4 && dist <= max_bond {
                    let order = if (ai.element == "C" && aj.element == "O"
                        || ai.element == "O" && aj.element == "C")
                        && dist < 1.24
                    {
                        if dist < 1.17 { 3 } else { 2 }
                    } else {
                        1
                    };
                    self.bonds.push(Bond3 { a: i, b: j, order });
                }
            }
        }
    }

    #[cfg(test)]
    pub(super) fn periodic_image_bonds(&self) -> Vec<PeriodicBond> {
        let Some(cell) = self.cell else {
            return Vec::new();
        };
        if self.atoms.len() > 400 {
            return Vec::new();
        }
        let mut out = Vec::new();
        let n = self.atoms.len();
        for i in 0..n {
            let Some(ai) = self.atoms.get(i) else {
                continue;
            };
            for j in 0..n {
                let Some(aj) = self.atoms.get(j) else {
                    continue;
                };
                if should_skip_ionic_pair(&ai.element, &aj.element) {
                    continue;
                }
                let cutoff = pair_bond_cutoff(&ai.element, &aj.element);
                for ix in -1_i8..=1 {
                    for iy in -1_i8..=1 {
                        for iz in -1_i8..=1 {
                            if ix == 0 && iy == 0 && iz == 0 {
                                continue;
                            }
                            let shift =
                                cell.cartesian([f64::from(ix), f64::from(iy), f64::from(iz)]);
                            let img = add3(aj.xyz, shift);
                            let d = len3(sub3(img, ai.xyz));
                            if d > 0.4 && d <= cutoff {
                                out.push(PeriodicBond {
                                    p1: ai.xyz,
                                    p2: img,
                                    el1: ai.element.clone(),
                                    el2: aj.element.clone(),
                                });
                            }
                        }
                    }
                }
            }
        }
        out
    }

    pub(super) fn has_polyhedra(&self) -> bool {
        !self.coordination_polyhedra().is_empty()
    }

    /// True if the periodic lattice is cubic (`a ≈ b ≈ c`, `α ≈ β ≈ γ ≈ 90°`).
    pub(super) fn is_cubic(&self) -> bool {
        let Some(cell) = self.cell else {
            return false;
        };
        let p = cell.parameters();
        (p[0] - p[1]).abs() < 0.05
            && (p[1] - p[2]).abs() < 0.05
            && (p[3] - 90.0).abs() < 0.5
            && (p[4] - 90.0).abs() < 0.5
            && (p[5] - 90.0).abs() < 0.5
    }

    /// Total unique undirected bond count including periodic boundary crossings.
    /// Counts each canonical `(i, j, cell_shift)` pair once across all 27 lattice shifts
    /// so boundary-crossing bonds are neither omitted nor double-counted.
    pub(super) fn total_bond_count(&self) -> usize {
        let Some(cell) = self.cell else {
            return self.bonds.len();
        };
        let n = self.atoms.len();
        if n > 400 || !self.crossings.is_empty() {
            return self.bonds.len() + self.crossings.len();
        }
        let mut count = 0usize;
        for i in 0..n {
            let Some(ai) = self.atoms.get(i) else {
                continue;
            };
            for j in i..n {
                let Some(aj) = self.atoms.get(j) else {
                    continue;
                };
                if should_skip_ionic_pair(&ai.element, &aj.element) {
                    continue;
                }
                let cutoff = pair_bond_cutoff(&ai.element, &aj.element);
                for ix in -1_i8..=1 {
                    for iy in -1_i8..=1 {
                        for iz in -1_i8..=1 {
                            if i == j && (ix, iy, iz) <= (0, 0, 0) {
                                continue;
                            }
                            let shift =
                                cell.cartesian([f64::from(ix), f64::from(iy), f64::from(iz)]);
                            let d = len3(sub3(add3(aj.xyz, shift), ai.xyz));
                            if d > 0.4 && d <= cutoff {
                                count += 1;
                            }
                        }
                    }
                }
            }
        }
        count
    }

    /// Exact primitive interplanar spacing `d_hkl` in Ångström for Miller indices `(h, k, l)`.
    pub(super) fn miller_d_spacing(&self, h: i32, k: i32, l: i32) -> Option<f64> {
        let cell = self.cell?;
        let g = gcd_i64(gcd_i64(i64::from(h), i64::from(k)), i64::from(l));
        if g == 0 {
            return None;
        }
        let (hr, kr, lr) = (i64::from(h) / g, i64::from(k) / g, i64::from(l) / g);
        let recip = cell.reciprocal()?;
        let n_vec = add3(
            scale3(recip[0], hr as f64),
            add3(scale3(recip[1], kr as f64), scale3(recip[2], lr as f64)),
        );
        let n_len = len3(n_vec);
        (n_len > 1e-9).then_some(std::f64::consts::TAU / n_len)
    }

    pub(super) fn coordination_polyhedra(&self) -> Vec<Polyhedron> {
        let Some(cell) = self.cell else {
            return Vec::new();
        };
        if self.atoms.len() > 260 {
            return Vec::new();
        }
        let mut polyhedra = Vec::new();
        for (i, center) in self.atoms.iter().enumerate() {
            if !is_polyhedron_center(&center.element) {
                continue;
            }
            let mut ligands: Vec<[f64; 3]> = Vec::new();
            for (j, other) in self.atoms.iter().enumerate() {
                if !is_polyhedron_ligand(&other.element) {
                    continue;
                }
                let cutoff = pair_bond_cutoff(&center.element, &other.element);
                for ix in -1_i8..=1 {
                    for iy in -1_i8..=1 {
                        for iz in -1_i8..=1 {
                            if i == j && ix == 0 && iy == 0 && iz == 0 {
                                continue;
                            }
                            let shift =
                                cell.cartesian([f64::from(ix), f64::from(iy), f64::from(iz)]);
                            let pos = add3(other.xyz, shift);
                            let d = len3(sub3(pos, center.xyz));
                            if d > 0.5 && d <= cutoff {
                                ligands.push(pos);
                            }
                        }
                    }
                }
            }
            if ligands.len() < 4 || ligands.len() > 8 {
                continue;
            }
            let faces = convex_hull_faces(&ligands, center.xyz);
            if !faces.is_empty() {
                polyhedra.push(Polyhedron {
                    center_element: center.element.clone(),
                    faces,
                });
            }
        }
        polyhedra
    }

    fn displacement(&self, p: [f64; 3], q: [f64; 3]) -> [f64; 3] {
        match &self.cell {
            Some(cell) => cell.minimum_image(p, q),
            None => sub3(q, p),
        }
    }

    pub(super) fn distance_between(&self, p: [f64; 3], q: [f64; 3]) -> f64 {
        len3(self.displacement(p, q))
    }

    pub(super) fn measure_distance(&self, i: usize, j: usize) -> Option<f64> {
        let a = self.atoms.get(i)?;
        let b = self.atoms.get(j)?;
        Some(self.distance_between(a.xyz, b.xyz))
    }

    pub(super) fn measure_angle_deg(&self, i: usize, j: usize, k: usize) -> Option<f64> {
        let a = self.atoms.get(i)?;
        let b = self.atoms.get(j)?;
        let c = self.atoms.get(k)?;
        let v1 = match &self.cell {
            Some(cell) => cell.minimum_image(b.xyz, a.xyz),
            None => sub3(a.xyz, b.xyz),
        };
        let v2 = match &self.cell {
            Some(cell) => cell.minimum_image(b.xyz, c.xyz),
            None => sub3(c.xyz, b.xyz),
        };
        let l1 = len3(v1);
        let l2 = len3(v2);
        if l1 < 1e-8 || l2 < 1e-8 {
            return None;
        }
        Some(
            (dot3(v1, v2) / (l1 * l2))
                .clamp(-1.0, 1.0)
                .acos()
                .to_degrees(),
        )
    }

    pub(super) fn measure_dihedral_deg(
        &self,
        i: usize,
        j: usize,
        k: usize,
        l: usize,
    ) -> Option<f64> {
        let p0 = self.atoms.get(i)?.xyz;
        let p1 = self.atoms.get(j)?.xyz;
        let p2 = self.atoms.get(k)?.xyz;
        let p3 = self.atoms.get(l)?.xyz;
        let b0 = sub3(p0, p1);
        let b1 = sub3(p2, p1);
        let b2 = sub3(p3, p2);
        let b1_len = len3(b1);
        if b1_len < 1e-8 {
            return None;
        }
        let b1_u = scale3(b1, 1.0 / b1_len);
        let v = sub3(b0, scale3(b1_u, dot3(b0, b1_u)));
        let w = sub3(b2, scale3(b1_u, dot3(b2, b1_u)));
        let x = dot3(v, w);
        let y = dot3(cross3(b1_u, v), w);
        Some(y.atan2(x).to_degrees())
    }

    /// Collect all atoms in `start`'s connected substituent when the direct bond
    /// `(start, blocked)` is cut. If another path reaches `blocked` (i.e. they share
    /// a ring), falls back to `[start]` so ring edits never drag the rest of the molecule.
    fn connected_fragment(&self, start: usize, blocked: usize) -> Vec<usize> {
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();
        visited.insert(start);
        queue.push_back(start);
        while let Some(u) = queue.pop_front() {
            for bond in &self.bonds {
                let next = if bond.a == u {
                    bond.b
                } else if bond.b == u {
                    bond.a
                } else {
                    continue;
                };
                if next == blocked {
                    if u != start {
                        // Reached `blocked` via an alternate ring path.
                        return vec![start];
                    }
                    continue;
                }
                if visited.contains(&next) {
                    continue;
                }
                visited.insert(next);
                queue.push_back(next);
            }
        }
        visited.into_iter().collect()
    }

    pub(super) fn set_bond_length_with_modes(
        &mut self,
        a: usize,
        b: usize,
        target_angstrom: f64,
        end1: CoordMoveMode,
        end2: CoordMoveMode,
    ) -> bool {
        if a == b || !target_angstrom.is_finite() || !(0.4..=12.0).contains(&target_angstrom) {
            return false;
        }
        let (Some(pa), Some(pb)) = (
            self.atoms.get(a).map(|x| x.xyz),
            self.atoms.get(b).map(|x| x.xyz),
        ) else {
            return false;
        };
        let d = self.displacement(pa, pb);
        let cur = len3(d);
        if !cur.is_finite() || cur < 1e-6 {
            return false;
        }
        let delta = scale3(d, (target_angstrom - cur) / cur);
        // Stretching past an image boundary would leave a different, shorter bond.
        if self.cell.is_some()
            && (self.distance_between(pa, add3(pb, delta)) - target_angstrom).abs() > 1e-6
        {
            return false;
        }
        let mut frag1 = match end1 {
            CoordMoveMode::Fixed => Vec::new(),
            CoordMoveMode::Atom => vec![a],
            CoordMoveMode::Group => self.connected_fragment(a, b),
        };
        let mut frag2 = match end2 {
            CoordMoveMode::Fixed => Vec::new(),
            CoordMoveMode::Atom => vec![b],
            CoordMoveMode::Group => self.connected_fragment(b, a),
        };
        // Honor Cartesian frozen locks: hold any side that contains a frozen atom so
        // frozen groups stay strictly immovable during internal-coordinate edits.
        if frag1
            .iter()
            .any(|&i| self.atoms.get(i).is_some_and(|x| x.frozen))
        {
            frag1.clear();
        }
        if frag2
            .iter()
            .any(|&i| self.atoms.get(i).is_some_and(|x| x.frozen))
        {
            frag2.clear();
        }
        let move1 = !frag1.is_empty();
        let move2 = !frag2.is_empty();
        if !move1 && !move2 {
            return false;
        }
        let share = if move1 && move2 { 0.5 } else { 1.0 };
        let d1 = scale3(delta, -share);
        let d2 = scale3(delta, share);
        for idx in frag1 {
            if let Some(atom) = self.atoms.get_mut(idx) {
                atom.xyz = add3(atom.xyz, d1);
            }
        }
        for idx in frag2 {
            if let Some(atom) = self.atoms.get_mut(idx) {
                atom.xyz = add3(atom.xyz, d2);
            }
        }
        true
    }

    pub(super) fn set_bond_angle_deg_with_modes(
        &mut self,
        a: usize,
        b: usize,
        c: usize,
        target_deg: f64,
        end1: CoordMoveMode,
        end2: CoordMoveMode,
    ) -> bool {
        if !target_deg.is_finite() || !(15.0..=179.5).contains(&target_deg) {
            return false;
        }
        let Some(cur_deg) = self.measure_angle_deg(a, b, c) else {
            return false;
        };
        let (Some(pa), Some(pb), Some(pc)) = (
            self.atoms.get(a).map(|x| x.xyz),
            self.atoms.get(b).map(|x| x.xyz),
            self.atoms.get(c).map(|x| x.xyz),
        ) else {
            return false;
        };
        let v1 = sub3(pa, pb);
        let v2 = sub3(pc, pb);
        let axis = cross3(v1, v2);
        let axis_len = len3(axis);
        if axis_len < 1e-6 {
            return false;
        }
        let axis_u = scale3(axis, 1.0 / axis_len);
        let delta_rad = (target_deg - cur_deg).to_radians();
        let mut frag1 = match end1 {
            CoordMoveMode::Fixed => Vec::new(),
            CoordMoveMode::Atom => vec![a],
            CoordMoveMode::Group => self.connected_fragment(a, b),
        };
        let mut frag2 = match end2 {
            CoordMoveMode::Fixed => Vec::new(),
            CoordMoveMode::Atom => vec![c],
            CoordMoveMode::Group => self.connected_fragment(c, b),
        };
        // If a and c are connected around a ring not through b, keep ends cleanly disjoint.
        if frag1.contains(&c) {
            frag1 = vec![a];
        }
        if frag2.contains(&a) {
            frag2 = vec![c];
        }
        if frag1
            .iter()
            .any(|&i| self.atoms.get(i).is_some_and(|x| x.frozen))
        {
            frag1.clear();
        }
        if frag2
            .iter()
            .any(|&i| self.atoms.get(i).is_some_and(|x| x.frozen))
        {
            frag2.clear();
        }
        let move1 = !frag1.is_empty();
        let move2 = !frag2.is_empty();
        if !move1 && !move2 {
            return false;
        }
        let share = if move1 && move2 { 0.5 } else { 1.0 };
        for idx in frag1 {
            if let Some(atom) = self.atoms.get_mut(idx) {
                let rel = sub3(atom.xyz, pb);
                atom.xyz = add3(pb, rotate_around_axis(rel, axis_u, -delta_rad * share));
            }
        }
        for idx in frag2 {
            if let Some(atom) = self.atoms.get_mut(idx) {
                let rel = sub3(atom.xyz, pb);
                atom.xyz = add3(pb, rotate_around_axis(rel, axis_u, delta_rad * share));
            }
        }
        true
    }

    pub(super) fn set_dihedral_deg_with_modes(
        &mut self,
        atoms: [usize; 4],
        target_deg: f64,
        end1: CoordMoveMode,
        end2: CoordMoveMode,
    ) -> bool {
        let [a, b, c, d] = atoms;
        if !target_deg.is_finite() {
            return false;
        }
        let Some(cur_deg) = self.measure_dihedral_deg(a, b, c, d) else {
            return false;
        };
        let (Some(pb), Some(pc)) = (
            self.atoms.get(b).map(|x| x.xyz),
            self.atoms.get(c).map(|x| x.xyz),
        ) else {
            return false;
        };
        let axis = sub3(pc, pb);
        let axis_len = len3(axis);
        if axis_len < 1e-6 {
            return false;
        }
        let axis_u = scale3(axis, 1.0 / axis_len);
        let delta_rad = (target_deg - cur_deg).to_radians();

        // GaussView dihedral convention: Group rotates the entire substituent attached to B (end1)
        // or C (end2) around the B–C axis. When B–C is part of a ring, preserve any exocyclic
        // substituent attached to A or D (e.g., an entire –CH3 group) rather than detaching A / D
        // from its hydrogens; fall back to single atom only if A / D is also in the same ring.
        let mut frag1 = match end1 {
            CoordMoveMode::Fixed => Vec::new(),
            CoordMoveMode::Atom => vec![a],
            CoordMoveMode::Group => {
                let f = self.connected_fragment(b, c);
                if f.contains(&a) && !f.contains(&d) {
                    f
                } else {
                    let sub = self.connected_fragment(a, b);
                    if !sub.contains(&b) && !sub.contains(&c) && !sub.contains(&d) {
                        sub
                    } else {
                        vec![a]
                    }
                }
            }
        };
        let mut frag2 = match end2 {
            CoordMoveMode::Fixed => Vec::new(),
            CoordMoveMode::Atom => vec![d],
            CoordMoveMode::Group => {
                let f = self.connected_fragment(c, b);
                if f.contains(&d) && !f.contains(&a) {
                    f
                } else {
                    let sub = self.connected_fragment(d, c);
                    if !sub.contains(&a) && !sub.contains(&b) && !sub.contains(&c) {
                        sub
                    } else {
                        vec![d]
                    }
                }
            }
        };
        if frag1
            .iter()
            .any(|&i| self.atoms.get(i).is_some_and(|x| x.frozen))
        {
            frag1.clear();
        }
        if frag2
            .iter()
            .any(|&i| self.atoms.get(i).is_some_and(|x| x.frozen))
        {
            frag2.clear();
        }
        let move1 = !frag1.is_empty();
        let move2 = !frag2.is_empty();
        if !move1 && !move2 {
            return false;
        }
        let share = if move1 && move2 { 0.5 } else { 1.0 };
        for idx in frag1 {
            if let Some(atom) = self.atoms.get_mut(idx) {
                let rel = sub3(atom.xyz, pb);
                atom.xyz = add3(pb, rotate_around_axis(rel, axis_u, -delta_rad * share));
            }
        }
        for idx in frag2 {
            if let Some(atom) = self.atoms.get_mut(idx) {
                let rel = sub3(atom.xyz, pc);
                atom.xyz = add3(pc, rotate_around_axis(rel, axis_u, delta_rad * share));
            }
        }
        true
    }

    /// Build an undirected adjacency list from explicit bonds.
    pub(super) fn adjacency(&self) -> Vec<Vec<usize>> {
        let mut adj = vec![Vec::new(); self.atoms.len()];
        for b in &self.bonds {
            if b.a < self.atoms.len() && b.b < self.atoms.len() && b.a != b.b {
                if let Some(list) = adj.get_mut(b.a)
                    && !list.contains(&b.b)
                {
                    list.push(b.b);
                }
                if let Some(list) = adj.get_mut(b.b)
                    && !list.contains(&b.a)
                {
                    list.push(b.a);
                }
            }
        }
        adj
    }

    /// Whether this structure contains at least one metal atom (organometallic / slab / crystal).
    pub(super) fn has_metals(&self) -> bool {
        self.atoms.iter().any(|a| is_metal_element(&a.element))
    }

    /// Smart Selection: select chemical groups, ligands, rings, molecules, slab layers,
    /// adsorbates, or topological shells from the current ordered selection seed.
    pub(super) fn smart_select(
        &self,
        seed: &[usize],
        kind: SmartSelectKind,
    ) -> Result<(Vec<usize>, String), String> {
        let n = self.atoms.len();
        if n == 0 {
            return Err("Structure has no atoms".into());
        }
        let valid_seed: Vec<usize> = seed.iter().copied().filter(|&i| i < n).collect();
        let adj = self.adjacency();

        let preserve_order = |set: &HashSet<usize>| -> Vec<usize> {
            let mut out = Vec::with_capacity(set.len());
            for &i in &valid_seed {
                if set.contains(&i) && !out.contains(&i) {
                    out.push(i);
                }
            }
            let mut rest: Vec<usize> = set.iter().copied().filter(|i| !out.contains(i)).collect();
            rest.sort_unstable();
            out.extend(rest);
            out
        };

        match kind {
            SmartSelectKind::Adsorbate => {
                let Some(cell) = self.cell else {
                    return Err("Adsorbate selection requires a periodic slab".into());
                };
                let (n_hat, max_sub_h, _) = self.slab_layer_info(&cell)?;
                let mut set = HashSet::new();
                let mut queue = VecDeque::new();
                for (i, atom) in self.atoms.iter().enumerate() {
                    if !is_metal_element(&atom.element) && dot3(atom.xyz, n_hat) > max_sub_h + 0.55
                    {
                        set.insert(i);
                        queue.push_back(i);
                    }
                }
                while let Some(u) = queue.pop_front() {
                    if let Some(nbs) = adj.get(u) {
                        for &v in nbs {
                            if !set.contains(&v)
                                && self
                                    .atoms
                                    .get(v)
                                    .is_some_and(|a| !is_metal_element(&a.element))
                            {
                                set.insert(v);
                                queue.push_back(v);
                            }
                        }
                    }
                }
                if set.is_empty() {
                    return Err("No surface adsorbates found above the top slab layer".into());
                }
                let out = preserve_order(&set);
                let cnt = out.len();
                Ok((out, format!("Selected adsorbate ({cnt} atoms)")))
            }
            SmartSelectKind::Layer | SmartSelectKind::LayersBelow => {
                let Some(cell) = self.cell else {
                    return Err("Layer selection requires a periodic slab".into());
                };
                let Some(&anchor) = valid_seed.last() else {
                    return Err("Pick a slab atom first to select its layer".into());
                };
                let (_, _, layers) = self.slab_layer_info(&cell)?;
                let Some(layer_idx) = layers.iter().position(|lay| lay.contains(&anchor)) else {
                    return Err("Selected atom is not in a substrate layer".into());
                };
                let mut set = HashSet::new();
                if kind == SmartSelectKind::Layer {
                    if let Some(lay) = layers.get(layer_idx) {
                        set.extend(lay.iter().copied());
                    }
                    let out = preserve_order(&set);
                    let cnt = out.len();
                    Ok((
                        out,
                        format!("Selected slab layer {} ({cnt} atoms)", layer_idx + 1),
                    ))
                } else {
                    for lay in layers.iter().take(layer_idx + 1) {
                        set.extend(lay.iter().copied());
                    }
                    let out = preserve_order(&set);
                    let cnt = out.len();
                    Ok((
                        out,
                        format!(
                            "Selected bottom {} {} ({cnt} atoms)",
                            layer_idx + 1,
                            if layer_idx == 0 { "layer" } else { "layers" }
                        ),
                    ))
                }
            }
            SmartSelectKind::Molecule => {
                let Some(&anchor) = valid_seed.last() else {
                    return Err("Pick an atom first".into());
                };
                let mut set = HashSet::new();
                for &s in &valid_seed {
                    set.extend(bfs_component(&adj, s, None));
                }
                if set.is_empty() {
                    set.insert(anchor);
                }
                let out = preserve_order(&set);
                let cnt = out.len();
                Ok((out, format!("Selected molecule ({cnt} atoms)")))
            }
            SmartSelectKind::Group => {
                let Some(&anchor) = valid_seed.last() else {
                    return Err("Pick 1 atom (or 2 bonded atoms) to select a group".into());
                };
                // 2 bonded atoms A -> B: cut bond A-B and take B's substituent branch.
                if let [a, b] = *valid_seed.as_slice()
                    && adj.get(a).is_some_and(|nbs| nbs.contains(&b))
                {
                    let comp = bfs_component(&adj, b, Some((a, b)));
                    if !comp.contains(&a) {
                        let mut out = vec![b];
                        let mut rest: Vec<usize> = comp.into_iter().filter(|&i| i != b).collect();
                        rest.sort_unstable();
                        out.extend(rest);
                        let cnt = out.len();
                        return Ok((out, format!("Selected substituent group ({cnt} atoms)")));
                    }
                    // Bond A-B is inside a ring: select the ring system containing B.
                    if let Ok((ring, _)) = self.smart_select(&[b], SmartSelectKind::Ring) {
                        let cnt = ring.len();
                        return Ok((
                            ring,
                            format!("Bond is in a ring — selected ring system ({cnt} atoms)"),
                        ));
                    }
                }
                // 1 atom X: find Tarjan bridges in X's component and cut the bridge closest to core.
                let comp = bfs_component(&adj, anchor, None);
                if comp.len() <= 1 {
                    return Ok((vec![anchor], "Selected single atom".into()));
                }
                let bridges = tarjan_bridges(&adj, &comp);
                // Partition `comp` into 2-edge-connected blocks (dropping all bridges).
                let mut block_of: HashMap<usize, usize> = HashMap::new();
                let mut blocks: Vec<Vec<usize>> = Vec::new();
                for &u in &comp {
                    if block_of.contains_key(&u) {
                        continue;
                    }
                    let bid = blocks.len();
                    let mut blk = Vec::new();
                    let mut q = VecDeque::new();
                    block_of.insert(u, bid);
                    q.push_back(u);
                    while let Some(cur) = q.pop_front() {
                        blk.push(cur);
                        if let Some(nbs) = adj.get(cur) {
                            for &v in nbs {
                                let edge = (cur.min(v), cur.max(v));
                                if !bridges.contains(&edge) && !block_of.contains_key(&v) {
                                    block_of.insert(v, bid);
                                    q.push_back(v);
                                }
                            }
                        }
                    }
                    blocks.push(blk);
                }
                // Identify the core block: prefers metal center, else largest cyclic block (>= 3),
                // else heaviest atom with highest degree.
                let core_bid = blocks
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, blk)| {
                        let has_metal = blk.iter().any(|&i| {
                            self.atoms
                                .get(i)
                                .is_some_and(|a| is_metal_element(&a.element))
                        });
                        let is_ring = blk.len() >= 3;
                        let heavy = blk
                            .iter()
                            .filter(|&&i| self.atoms.get(i).is_some_and(|a| a.element != "H"))
                            .count();
                        let deg: usize = blk.iter().map(|&i| adj.get(i).map_or(0, Vec::len)).sum();
                        (has_metal, is_ring, blk.len(), heavy, deg)
                    })
                    .map_or(0, |(bid, _)| bid);
                let anchor_bid = block_of.get(&anchor).copied().unwrap_or(0);
                if anchor_bid == core_bid {
                    // Anchor is in the core ring system or central atom; select that core (or molecule if acyclic).
                    let set: HashSet<usize> = match blocks.get(core_bid) {
                        Some(core) if core.len() >= 3 => core.iter().copied().collect(),
                        _ => comp,
                    };
                    let out = preserve_order(&set);
                    let cnt = out.len();
                    return Ok((out, format!("Selected core group ({cnt} atoms)")));
                }
                // Find the unique bridge-tree path from `anchor_bid` to `core_bid`, and cut the
                // bridge incident to `core_bid` so the entire substituent attached to the core is chosen.
                let mut tree_adj: Vec<Vec<(usize, (usize, usize))>> =
                    vec![Vec::new(); blocks.len()];
                for &(u, v) in &bridges {
                    if let (Some(&bu), Some(&bv)) = (block_of.get(&u), block_of.get(&v))
                        && bu != bv
                    {
                        if let Some(list) = tree_adj.get_mut(bu) {
                            list.push((bv, (u, v)));
                        }
                        if let Some(list) = tree_adj.get_mut(bv) {
                            list.push((bu, (u, v)));
                        }
                    }
                }
                let mut parent: HashMap<usize, (usize, (usize, usize))> = HashMap::new();
                let mut q = VecDeque::new();
                q.push_back(anchor_bid);
                let mut seen = HashSet::new();
                seen.insert(anchor_bid);
                while let Some(cur) = q.pop_front() {
                    if cur == core_bid {
                        break;
                    }
                    if let Some(edges) = tree_adj.get(cur) {
                        for &(nxt, edge) in edges {
                            if seen.insert(nxt) {
                                parent.insert(nxt, (cur, edge));
                                q.push_back(nxt);
                            }
                        }
                    }
                }
                let cut_edge = parent.get(&core_bid).map(|&(_, edge)| edge);
                let branch = bfs_component(&adj, anchor, cut_edge);
                let out = preserve_order(&branch);
                let cnt = out.len();
                Ok((out, format!("Selected group ({cnt} atoms)")))
            }
            SmartSelectKind::Ligand => {
                let Some(&anchor) = valid_seed.last() else {
                    return Err("Pick a ligand or metal atom first".into());
                };
                // Build nonmetal-only graph (dropping all bonds touching a metal).
                let mut nm_adj = vec![Vec::new(); n];
                for b in &self.bonds {
                    if b.a < n
                        && b.b < n
                        && b.a != b.b
                        && self
                            .atoms
                            .get(b.a)
                            .is_some_and(|a| !is_metal_element(&a.element))
                        && self
                            .atoms
                            .get(b.b)
                            .is_some_and(|a| !is_metal_element(&a.element))
                    {
                        if let Some(list) = nm_adj.get_mut(b.a) {
                            list.push(b.b);
                        }
                        if let Some(list) = nm_adj.get_mut(b.b) {
                            list.push(b.a);
                        }
                    }
                }
                let anchor_is_metal = self
                    .atoms
                    .get(anchor)
                    .is_some_and(|a| is_metal_element(&a.element));
                if anchor_is_metal {
                    // From a metal center, select all directly coordinated nonmetal ligands.
                    let mut set = HashSet::new();
                    if let Some(nbs) = adj.get(anchor) {
                        for &nb in nbs {
                            if self
                                .atoms
                                .get(nb)
                                .is_some_and(|a| !is_metal_element(&a.element))
                            {
                                set.extend(bfs_component(&nm_adj, nb, None));
                            }
                        }
                    }
                    if set.is_empty() {
                        return Err("No ligands coordinated to this metal atom".into());
                    }
                    let out = preserve_order(&set);
                    let cnt = out.len();
                    Ok((out, format!("Selected coordinated ligands ({cnt} atoms)")))
                } else {
                    let lig = bfs_component(&nm_adj, anchor, None);
                    let mut metals = HashSet::new();
                    for &u in &lig {
                        if let Some(nbs) = adj.get(u) {
                            for &v in nbs {
                                if self
                                    .atoms
                                    .get(v)
                                    .is_some_and(|a| is_metal_element(&a.element))
                                {
                                    metals.insert(v);
                                }
                            }
                        }
                    }
                    if metals.is_empty() {
                        return Err(
                            "Selected fragment is not coordinated to a metal (use Group or Molecule)"
                                .into(),
                        );
                    }
                    let out = preserve_order(&lig);
                    let cnt = out.len();
                    let kind_lbl = if metals.len() > 1 {
                        "bridging ligand"
                    } else {
                        "ligand"
                    };
                    Ok((out, format!("Selected {kind_lbl} ({cnt} atoms)")))
                }
            }
            SmartSelectKind::Ring => {
                let Some(&anchor) = valid_seed.last() else {
                    return Err("Pick an atom in a ring first".into());
                };
                // Prefer nonmetal edges so chelates / metallacycles don't merge separate ligands.
                let mut ring_adj = vec![Vec::new(); n];
                let anchor_is_metal = self
                    .atoms
                    .get(anchor)
                    .is_some_and(|a| is_metal_element(&a.element));
                for b in &self.bonds {
                    if b.a < n && b.b < n && b.a != b.b {
                        let skip = !anchor_is_metal
                            && (self
                                .atoms
                                .get(b.a)
                                .is_some_and(|a| is_metal_element(&a.element))
                                || self
                                    .atoms
                                    .get(b.b)
                                    .is_some_and(|a| is_metal_element(&a.element)));
                        if !skip {
                            if let Some(list) = ring_adj.get_mut(b.a) {
                                list.push(b.b);
                            }
                            if let Some(list) = ring_adj.get_mut(b.b) {
                                list.push(b.a);
                            }
                        }
                    }
                }
                let comp = bfs_component(&ring_adj, anchor, None);
                let bridges = tarjan_bridges(&ring_adj, &comp);
                let mut set = HashSet::new();
                let mut q = VecDeque::new();
                set.insert(anchor);
                q.push_back(anchor);
                while let Some(cur) = q.pop_front() {
                    if let Some(nbs) = ring_adj.get(cur) {
                        for &v in nbs {
                            let edge = (cur.min(v), cur.max(v));
                            if !bridges.contains(&edge) && set.insert(v) {
                                q.push_back(v);
                            }
                        }
                    }
                }
                if set.len() < 3 {
                    return Err("Selected atom is not part of a ring".into());
                }
                let out = preserve_order(&set);
                let cnt = out.len();
                Ok((out, format!("Selected ring system ({cnt} atoms)")))
            }
            SmartSelectKind::SameElement => {
                if valid_seed.is_empty() {
                    return Err("Pick an atom first".into());
                }
                let els: HashSet<&str> = valid_seed
                    .iter()
                    .filter_map(|&i| self.atoms.get(i).map(|a| a.element.as_str()))
                    .collect();
                let scope: HashSet<usize> = if self.cell.is_some() {
                    (0..n).collect()
                } else {
                    let mut sc = HashSet::new();
                    for &s in &valid_seed {
                        sc.extend(bfs_component(&adj, s, None));
                    }
                    sc
                };
                let set: HashSet<usize> = scope
                    .into_iter()
                    .filter(|&i| {
                        self.atoms
                            .get(i)
                            .is_some_and(|a| els.contains(a.element.as_str()))
                    })
                    .collect();
                let out = preserve_order(&set);
                let cnt = out.len();
                Ok((out, format!("Selected {cnt} matching-element atoms")))
            }
            SmartSelectKind::Grow => {
                if valid_seed.is_empty() {
                    return Err("Pick at least one atom to grow selection".into());
                }
                let mut set: HashSet<usize> = valid_seed.iter().copied().collect();
                for &u in &valid_seed {
                    if let Some(nbs) = adj.get(u) {
                        set.extend(nbs.iter().copied());
                    }
                }
                let out = preserve_order(&set);
                let cnt = out.len();
                Ok((out, format!("Grew selection to {cnt} atoms")))
            }
            SmartSelectKind::Shrink => {
                if valid_seed.len() <= 1 {
                    return Err("Selection cannot shrink further".into());
                }
                let cur: HashSet<usize> = valid_seed.iter().copied().collect();
                let mut interior = HashSet::new();
                for &u in &valid_seed {
                    let all_in = adj
                        .get(u)
                        .is_some_and(|nbs| !nbs.is_empty() && nbs.iter().all(|v| cur.contains(v)));
                    if all_in {
                        interior.insert(u);
                    }
                }
                if interior.is_empty()
                    && let Some(&first) = valid_seed.first()
                {
                    interior.insert(first);
                }
                let out = preserve_order(&interior);
                let cnt = out.len();
                Ok((out, format!("Shrank selection to {cnt} atoms")))
            }
            SmartSelectKind::Invert => {
                let cur: HashSet<usize> = valid_seed.iter().copied().collect();
                // Prefer inverting within the current molecule; fall back to whole structure.
                let mol_scope: HashSet<usize> = if self.cell.is_none()
                    && let Some(&anchor) = valid_seed.first()
                {
                    let m = bfs_component(&adj, anchor, None);
                    if m.len() > cur.len() && cur.is_subset(&m) {
                        m
                    } else {
                        (0..n).collect()
                    }
                } else {
                    (0..n).collect()
                };
                let inv: HashSet<usize> = mol_scope.difference(&cur).copied().collect();
                let mut out: Vec<usize> = inv.into_iter().collect();
                out.sort_unstable();
                let cnt = out.len();
                Ok((out, format!("Inverted selection ({cnt} atoms)")))
            }
        }
    }

    /// Cluster substrate atoms of a periodic slab into bottom-to-top atomic layers along `a × b`.
    #[allow(clippy::type_complexity)]
    fn slab_layer_info(&self, cell: &Lattice) -> Result<([f64; 3], f64, Vec<Vec<usize>>), String> {
        let (va, vb, vc) = (cell.vectors[0], cell.vectors[1], cell.vectors[2]);
        let raw_n = cross3(va, vb);
        let nl = len3(raw_n);
        if nl < 1e-6 {
            return Err("Degenerate slab surface vectors".into());
        }
        let mut n_hat = scale3(raw_n, 1.0 / nl);
        if dot3(n_hat, vc) < 0.0 {
            n_hat = scale3(n_hat, -1.0);
        }
        let c_height = dot3(vc, n_hat).abs().max(1.0);
        let has_metal = self.has_metals();
        let mut sub_heights: Vec<(usize, f64)> = self
            .atoms
            .iter()
            .enumerate()
            .filter(|(_, a)| !has_metal || is_metal_element(&a.element))
            .map(|(i, a)| {
                let h = dot3(a.xyz, n_hat).rem_euclid(c_height);
                (i, h)
            })
            .collect();
        if sub_heights.is_empty() {
            return Err("No substrate atoms found".into());
        }
        sub_heights.sort_by(|a, b| a.1.total_cmp(&b.1));
        // Find the largest circular gap (vacuum) to unwrap any boundary-crossing slab.
        let mut best_gap = -1.0_f64;
        let mut start_k = 0usize;
        for (k, &(_, h1)) in sub_heights.iter().enumerate() {
            let next_k = (k + 1) % sub_heights.len();
            let Some(&(_, next_h)) = sub_heights.get(next_k) else {
                continue;
            };
            let h2 = next_h + if next_k == 0 { c_height } else { 0.0 };
            let gap = h2 - h1;
            if gap > best_gap {
                best_gap = gap;
                start_k = next_k;
            }
        }
        let Some(&(_, base_h)) = sub_heights.get(start_k) else {
            return Err("No substrate atoms found".into());
        };
        let mut ordered: Vec<(usize, f64)> = Vec::with_capacity(sub_heights.len());
        for off in 0..sub_heights.len() {
            let Some(&(idx, h)) = sub_heights.get((start_k + off) % sub_heights.len()) else {
                continue;
            };
            let unwrapped = if h < base_h {
                h + c_height - base_h
            } else {
                h - base_h
            };
            ordered.push((idx, unwrapped));
        }
        let mut layers: Vec<Vec<usize>> = Vec::new();
        let mut prev_h = f64::NEG_INFINITY;
        for (idx, h) in ordered {
            if layers.is_empty() || h - prev_h > 0.55 {
                layers.push(vec![idx]);
            } else if let Some(last) = layers.last_mut() {
                last.push(idx);
            }
            prev_h = h;
        }
        let max_sub_h = self
            .atoms
            .iter()
            .filter(|a| !has_metal || is_metal_element(&a.element))
            .map(|a| dot3(a.xyz, n_hat))
            .fold(f64::NEG_INFINITY, f64::max);
        Ok((n_hat, max_sub_h, layers))
    }

    /// Compute the optimal unit direction for adding a new bond/valence to atom `idx`,
    /// following VSEPR geometry (0..3 neighbors) and spherical open-hemisphere maximization
    /// (4+ neighbors, e.g. surface terrace atoms on slabs).
    pub(super) fn best_open_valence_dir(&self, idx: usize) -> [f64; 3] {
        let Some(anchor) = self.atoms.get(idx) else {
            return [1.0, 0.0, 0.0];
        };
        let mut dirs: Vec<[f64; 3]> = Vec::new();
        for bond in &self.bonds {
            let other = if bond.a == idx {
                bond.b
            } else if bond.b == idx {
                bond.a
            } else {
                continue;
            };
            if let Some(nb) = self.atoms.get(other) {
                let d = match &self.cell {
                    Some(cell) => cell.minimum_image(anchor.xyz, nb.xyz),
                    None => sub3(nb.xyz, anchor.xyz),
                };
                let l = len3(d);
                if l > 1e-6 {
                    dirs.push(scale3(d, 1.0 / l));
                }
            }
        }
        // For periodic slabs/crystals, also consider periodic neighbor images so surface atoms
        // point cleanly into the vacuum hemisphere (+z).
        if let Some(cell) = self.cell
            && self.atoms.len() <= 400
        {
            for (j, nb) in self.atoms.iter().enumerate() {
                if j == idx || should_skip_ionic_pair(&anchor.element, &nb.element) {
                    continue;
                }
                let cutoff = pair_bond_cutoff(&anchor.element, &nb.element);
                let d = cell.minimum_image(anchor.xyz, nb.xyz);
                let l = len3(d);
                if l > 0.4 && l <= cutoff {
                    let u = scale3(d, 1.0 / l);
                    if !dirs.iter().any(|e| dot3(*e, u) > 0.96) {
                        dirs.push(u);
                    }
                }
            }
        }
        if dirs.is_empty() {
            return if self.is_slab() {
                [0.0, 0.0, 1.0]
            } else {
                [1.0, 0.0, 0.0]
            };
        }
        if dirs.len() == 1
            && let Some(&u) = dirs.first()
        {
            let max_order = self
                .bonds
                .iter()
                .filter(|b| b.a == idx || b.b == idx)
                .map(|b| b.order)
                .max()
                .unwrap_or(1);
            if max_order >= 3 || matches!(anchor.element.as_str(), "Be" | "Mg") {
                return scale3(u, -1.0);
            }
            let ref_v = if u[2].abs() < 0.85 {
                [0.0, 0.0, 1.0]
            } else {
                [0.0, 1.0, 0.0]
            };
            let perp_raw = cross3(u, ref_v);
            let perp = scale3(perp_raw, 1.0 / len3(perp_raw).max(1e-6));
            let (cos_a, sin_a) = if max_order == 2 || matches!(anchor.element.as_str(), "B" | "Al")
            {
                // 120° sp² trigonal angle.
                (-0.5_f64, 3.0_f64.sqrt() * 0.5)
            } else {
                // 109.47° sp³ tetrahedral angle.
                (-1.0_f64 / 3.0, (8.0_f64 / 9.0).sqrt())
            };
            let out = add3(scale3(u, cos_a), scale3(perp, sin_a));
            return scale3(out, 1.0 / len3(out).max(1e-6));
        }
        if dirs.len() == 2
            && let (Some(&u0), Some(&u1)) = (dirs.first(), dirs.get(1))
        {
            let max_order = self
                .bonds
                .iter()
                .filter(|b| b.a == idx || b.b == idx)
                .map(|b| b.order)
                .max()
                .unwrap_or(1);
            let sum = add3(u0, u1);
            let sum_len = len3(sum);
            let bisector = if sum_len > 1e-4 {
                scale3(sum, -1.0 / sum_len)
            } else {
                let ref_v = if u0[2].abs() < 0.85 {
                    [0.0, 0.0, 1.0]
                } else {
                    [0.0, 1.0, 0.0]
                };
                let p = cross3(u0, ref_v);
                scale3(p, 1.0 / len3(p).max(1e-6))
            };
            if max_order >= 2 || matches!(anchor.element.as_str(), "B" | "Al") {
                return bisector;
            }
            // Exact sp³ tetrahedral out-of-plane tilt (half-angle 54.7356° from bisector).
            let normal_raw = cross3(u0, u1);
            let n_len = len3(normal_raw);
            if n_len > 1e-4 {
                let normal = scale3(normal_raw, 1.0 / n_len);
                let cos_half = (1.0_f64 / 3.0).sqrt();
                let sin_half = (2.0_f64 / 3.0).sqrt();
                let out = add3(scale3(bisector, cos_half), scale3(normal, sin_half));
                return scale3(out, 1.0 / len3(out).max(1e-6));
            }
            return bisector;
        }
        if dirs.len() == 3
            && let (Some(&u0), Some(&u1), Some(&u2)) = (dirs.first(), dirs.get(1), dirs.get(2))
        {
            let sum = add3(u0, add3(u1, u2));
            let sum_len = len3(sum);
            if sum_len > 0.15 {
                return scale3(sum, -1.0 / sum_len);
            }
            let normal_raw = cross3(u0, u1);
            let n_len = len3(normal_raw);
            if n_len > 1e-4 {
                return scale3(normal_raw, 1.0 / n_len);
            }
        }
        // Fibonacci sphere search maximizing minimum angular separation from all neighbors.
        let samples = 64usize;
        let golden = std::f64::consts::PI * (3.0 - 5.0_f64.sqrt());
        let mut best_dir = [0.0, 0.0, 1.0];
        let mut best_score = f64::NEG_INFINITY;
        for k in 0..samples {
            let y = 1.0 - (f64::from(k as u32) + 0.5) * (2.0 / samples as f64);
            let r = (1.0 - y * y).max(0.0).sqrt();
            let theta = golden * f64::from(k as u32);
            let cand = [r * theta.cos(), r * theta.sin(), y];
            let max_dot = dirs
                .iter()
                .map(|d| dot3(cand, *d))
                .fold(f64::NEG_INFINITY, f64::max);
            let score = -max_dot;
            if score > best_score {
                best_score = score;
                best_dir = cand;
            }
        }
        best_dir
    }

    /// Ideal single/double bond length (Å) between two elements for fragment placement.
    pub(super) fn ideal_attach_distance(e1: &str, e2: &str, order: u8) -> f64 {
        let ra = f64::from(element_info(e1).1);
        let rb = f64::from(element_info(e2).1);
        let shrink = match order {
            2 => 0.89,
            3 => 0.81,
            _ => 1.0,
        };
        ((ra + rb) * shrink).clamp(0.74, 2.75)
    }

    /// Standard maximum covalent valence for main-group atoms (`None` for transition metals /
    /// heavy elements where coordination number is flexible).
    pub(super) fn max_standard_valence(symbol: &str) -> Option<i32> {
        match symbol {
            "H" | "F" | "Cl" | "Br" | "I" => Some(1),
            "O" | "Be" | "Mg" => Some(2),
            "B" | "Al" => Some(4),
            "C" | "Si" | "Ge" | "N" => Some(4),
            "P" | "As" => Some(5),
            "S" | "Se" => Some(6),
            _ => None,
        }
    }

    /// Typical neutral valence used when trimming excess H after in-place element mutation
    /// (e.g. mutating benzene `C` → `N` yields neutral pyridine `C₅H₅N`).
    fn neutral_valence(symbol: &str) -> Option<i32> {
        match symbol {
            "H" | "F" | "Cl" | "Br" | "I" => Some(1),
            "O" | "S" | "Se" => Some(2),
            "N" | "P" | "As" | "B" | "Al" => Some(3),
            "C" | "Si" | "Ge" => Some(4),
            _ => None,
        }
    }

    pub(super) fn bond_order_sum(&self, idx: usize) -> i32 {
        self.bonds
            .iter()
            .filter(|b| b.a == idx || b.b == idx)
            .map(|b| i32::from(b.order))
            .sum()
    }

    /// Remaining open valence on atom `idx`, or `None` when coordination is unrestricted (metals).
    pub(super) fn remaining_valence(&self, idx: usize) -> Option<i32> {
        let atom = self.atoms.get(idx)?;
        let max_v = Self::max_standard_valence(&atom.element)?;
        Some(max_v - self.bond_order_sum(idx))
    }

    /// GaussView-style **Add Valence** (`+H`): adds one hydrogen atom bonded to `idx`
    /// along the optimal open-valence direction, rejecting already-saturated main-group sites.
    pub(super) fn add_single_valence_h(&mut self, idx: usize) -> Result<usize, String> {
        let Some(anchor) = self.atoms.get(idx).cloned() else {
            return Err("Selected atom not found".into());
        };
        if let Some(rem) = self.remaining_valence(idx)
            && rem < 1
        {
            return Err(format!(
                "{} #{} is already valence-saturated",
                anchor.element,
                idx + 1
            ));
        }
        let dir = self.best_open_valence_dir(idx);
        let bond_len = Self::ideal_attach_distance(&anchor.element, "H", 1);
        let pos = add3(anchor.xyz, scale3(dir, bond_len));
        Ok(self.add_atom("H", pos, Some(idx)))
    }

    /// GaussView-style **Element Fragment** placement with valence validation:
    /// - `EmptySpace(pos)`: places a complete saturated element fragment (`CH₄`, `NH₃`, `H₂O`, etc.) at `pos`.
    /// - `ReplaceHydrogen(h_idx)`: substitutes a terminal H with the active element fragment in staggered conformation.
    /// - `AttachToAtom(parent_idx)` / `AttachAtPos { parent, pos }`: attaches along VSEPR or exact snap direction.
    /// - `ReplaceAtomInPlace(idx)`: mutates element symbol and trims excess H to match neutral valence (e.g. benzene → pyridine).
    pub(super) fn place_element_fragment(
        &mut self,
        element: &str,
        geom: ElementGeometry,
        placement: ElementPlacement,
    ) -> Result<usize, String> {
        let sym = clean_element(element);
        let h_bond_len = Self::ideal_attach_distance(&sym, "H", 1);

        // Helper: build an orthonormal frame `(dir, v, w)` around attachment axis `dir`,
        // staggered relative to `stagger_ref` if available.
        let build_frame = |dir: [f64; 3], stagger_ref: Option<[f64; 3]>| -> ([f64; 3], [f64; 3]) {
            let mut v = stagger_ref
                .map(|r| sub3(r, scale3(dir, dot3(r, dir))))
                .filter(|p| len3(*p) > 1e-4)
                .map(|p| scale3(p, -1.0 / len3(p))) // anti/staggered
                .unwrap_or_else(|| {
                    let ref_v = if dir[2].abs() < 0.85 {
                        [0.0, 0.0, 1.0]
                    } else {
                        [0.0, 1.0, 0.0]
                    };
                    let raw = cross3(dir, ref_v);
                    scale3(raw, 1.0 / len3(raw).max(1e-6))
                });
            let vl = len3(v);
            if vl > 1e-6 {
                v = scale3(v, 1.0 / vl);
            }
            let w = cross3(dir, v);
            (v, w)
        };

        match placement {
            ElementPlacement::ReplaceAtomInPlace(idx) => {
                if idx >= self.atoms.len() {
                    return Err("Target atom not found".into());
                }
                self.display_formula = None;
                if let Some(atom) = self.atoms.get_mut(idx) {
                    atom.element = sym.clone();
                }
                // Trim excess single-bonded hydrogens when mutating to a lower-valence element
                // (e.g. replacing a benzene C with N removes its C-H to yield pyridine).
                if let Some(target_v) = Self::neutral_valence(&sym) {
                    let excess = self.bond_order_sum(idx) - target_v;
                    if excess > 0 {
                        let mut to_remove = Vec::new();
                        for bond in &self.bonds {
                            if to_remove.len() >= (excess as usize) {
                                break;
                            }
                            let other = if bond.a == idx {
                                bond.b
                            } else if bond.b == idx {
                                bond.a
                            } else {
                                continue;
                            };
                            if bond.order == 1
                                && self.atoms.get(other).is_some_and(|a| a.element == "H")
                            {
                                to_remove.push(other);
                            }
                        }
                        if !to_remove.is_empty() {
                            let shift = to_remove.iter().filter(|&&h| h < idx).count();
                            self.delete_atoms(&to_remove);
                            return Ok(idx.saturating_sub(shift));
                        }
                    }
                }
                Ok(idx)
            }
            ElementPlacement::EmptySpace(pos) => {
                self.display_formula = None;
                let center_idx = self.add_atom(&sym, pos, None);
                let dirs = geom.local_ligand_dirs(false);
                for d in dirs {
                    let h_pos = add3(pos, scale3(d, h_bond_len));
                    self.add_atom("H", h_pos, Some(center_idx));
                }
                Ok(center_idx)
            }
            ElementPlacement::ReplaceHydrogen(h_idx) => {
                let parent_opt = self.bonds.iter().find_map(|b| {
                    if b.a == h_idx {
                        Some(b.b)
                    } else if b.b == h_idx {
                        Some(b.a)
                    } else {
                        None
                    }
                });
                let Some(mut parent_idx) = parent_opt else {
                    let pos = self.atoms.get(h_idx).map_or([0.0; 3], |a| a.xyz);
                    self.delete_atoms(&[h_idx]);
                    return self.place_element_fragment(
                        &sym,
                        geom,
                        ElementPlacement::EmptySpace(pos),
                    );
                };
                let (Some(p_atom), Some(h_atom)) = (
                    self.atoms.get(parent_idx).cloned(),
                    self.atoms.get(h_idx).cloned(),
                ) else {
                    return Err("Target hydrogen not found".into());
                };
                let order = geom.attach_bond_order(&sym);
                let extra_needed = i32::from(order) - 1;
                let mut sibling_h_to_drop = None;
                if extra_needed > 0
                    && let Some(rem) = self.remaining_valence(parent_idx)
                    && rem < extra_needed
                {
                    // For `=O` / `=S` substitution on a saturated C–H, drop one sibling H
                    // on the same parent (converting e.g. –CH3 → –CH=O cleanly without 5-valent C).
                    let sib_h = self.bonds.iter().find_map(|b| {
                        let other = if b.a == parent_idx && b.b != h_idx {
                            b.b
                        } else if b.b == parent_idx && b.a != h_idx {
                            b.a
                        } else {
                            return None;
                        };
                        (b.order == 1 && self.atoms.get(other).is_some_and(|a| a.element == "H"))
                            .then_some(other)
                    });
                    if let Some(sh) = sib_h {
                        sibling_h_to_drop = Some(sh);
                    } else {
                        return Err(format!(
                            "{} #{} has no open valence for double-bonded ={sym}",
                            p_atom.element,
                            parent_idx + 1
                        ));
                    }
                }
                self.display_formula = None;
                let mut target_h = h_idx;
                if let Some(sh) = sibling_h_to_drop {
                    self.delete_atoms(&[sh]);
                    if parent_idx > sh {
                        parent_idx -= 1;
                    }
                    if target_h > sh {
                        target_h -= 1;
                    }
                }
                let raw_dir = sub3(h_atom.xyz, p_atom.xyz);
                let dir = if len3(raw_dir) > 1e-6 {
                    scale3(raw_dir, 1.0 / len3(raw_dir))
                } else {
                    [1.0, 0.0, 0.0]
                };
                let stagger_ref = self.bonds.iter().find_map(|b| {
                    let other = if b.a == parent_idx && b.b != target_h {
                        b.b
                    } else if b.b == parent_idx && b.a != target_h {
                        b.a
                    } else {
                        return None;
                    };
                    self.atoms
                        .get(other)
                        .map(|nb| sub3(nb.xyz, p_atom.xyz))
                        .filter(|v| len3(*v) > 1e-6)
                });
                let bond_len = Self::ideal_attach_distance(&p_atom.element, &sym, order);
                let new_pos = add3(p_atom.xyz, scale3(dir, bond_len));
                if let Some(slot) = self.atoms.get_mut(target_h) {
                    slot.element = sym.clone();
                    slot.xyz = new_pos;
                    slot.charge = 0;
                    slot.frozen = false;
                }
                if order > 1 {
                    self.set_bond_order(parent_idx, target_h, order);
                }
                let (v, w) = build_frame(dir, stagger_ref);
                for local in geom.local_ligand_dirs(true) {
                    let world_dir = add3(
                        scale3(dir, local[0]),
                        add3(scale3(v, local[1]), scale3(w, local[2])),
                    );
                    let h_pos = add3(new_pos, scale3(world_dir, h_bond_len));
                    self.add_atom("H", h_pos, Some(target_h));
                }
                Ok(target_h)
            }
            ElementPlacement::AttachToAtom(parent_idx)
            | ElementPlacement::AttachAtPos {
                parent: parent_idx, ..
            } => {
                let Some(p_atom) = self.atoms.get(parent_idx).cloned() else {
                    return self.place_element_fragment(
                        &sym,
                        geom,
                        ElementPlacement::EmptySpace([0.0; 3]),
                    );
                };
                let order = geom.attach_bond_order(&sym);
                if let Some(rem) = self.remaining_valence(parent_idx)
                    && rem < i32::from(order)
                {
                    return Err(format!(
                        "{} #{} is valence-saturated (click an H to substitute, or Alt+click to replace)",
                        p_atom.element,
                        parent_idx + 1
                    ));
                }
                self.display_formula = None;
                let (dir, new_pos) = match placement {
                    ElementPlacement::AttachAtPos { pos, .. } => {
                        let d = sub3(pos, p_atom.xyz);
                        let l = len3(d);
                        let u = if l > 1e-6 {
                            scale3(d, 1.0 / l)
                        } else {
                            self.best_open_valence_dir(parent_idx)
                        };
                        let bond_len = Self::ideal_attach_distance(&p_atom.element, &sym, order);
                        (u, add3(p_atom.xyz, scale3(u, bond_len)))
                    }
                    _ => {
                        let u = self.best_open_valence_dir(parent_idx);
                        let bond_len = Self::ideal_attach_distance(&p_atom.element, &sym, order);
                        (u, add3(p_atom.xyz, scale3(u, bond_len)))
                    }
                };
                let stagger_ref = self.bonds.iter().find_map(|b| {
                    let other = if b.a == parent_idx {
                        b.b
                    } else if b.b == parent_idx {
                        b.a
                    } else {
                        return None;
                    };
                    self.atoms
                        .get(other)
                        .map(|nb| sub3(nb.xyz, p_atom.xyz))
                        .filter(|v| len3(*v) > 1e-6)
                });
                let new_idx = self.add_atom(&sym, new_pos, Some(parent_idx));
                if order > 1 {
                    self.set_bond_order(parent_idx, new_idx, order);
                }
                let (v, w) = build_frame(dir, stagger_ref);
                for local in geom.local_ligand_dirs(true) {
                    let world_dir = add3(
                        scale3(dir, local[0]),
                        add3(scale3(v, local[1]), scale3(w, local[2])),
                    );
                    let h_pos = add3(new_pos, scale3(world_dir, h_bond_len));
                    self.add_atom("H", h_pos, Some(new_idx));
                }
                Ok(new_idx)
            }
        }
    }

    pub(super) fn attach_fragment(
        &mut self,
        anchor_idx: Option<usize>,
        kind: FragmentKind,
    ) -> usize {
        self.attach_fragment_at(anchor_idx, [0.0, 0.0, 0.0], kind)
    }

    pub(super) fn attach_fragment_at(
        &mut self,
        anchor_idx: Option<usize>,
        free_pos: [f64; 3],
        kind: FragmentKind,
    ) -> usize {
        self.display_formula = None;
        let (parent_idx, base_pos, dir) = if let Some(idx) = anchor_idx
            && let Some(anchor) = self.atoms.get(idx).cloned()
        {
            let neighbors: Vec<usize> = self
                .bonds
                .iter()
                .filter_map(|b| {
                    if b.a == idx {
                        Some(b.b)
                    } else if b.b == idx {
                        Some(b.a)
                    } else {
                        None
                    }
                })
                .collect();
            if anchor.element == "H"
                && neighbors.len() == 1
                && let Some(&parent) = neighbors.first()
                && let Some(p_atom) = self.atoms.get(parent).cloned()
            {
                let v = sub3(anchor.xyz, p_atom.xyz);
                let l = len3(v).max(1e-6);
                let unit = scale3(v, 1.0 / l);
                self.delete_atoms(&[idx]);
                let new_parent = if parent > idx { parent - 1 } else { parent };
                (Some(new_parent), p_atom.xyz, unit)
            } else {
                let dir = self.best_open_valence_dir(idx);
                (Some(idx), anchor.xyz, dir)
            }
        } else {
            (None, free_pos, [1.0, 0.0, 0.0])
        };

        let ref_v = if dir[2].abs() < 0.85 {
            [0.0, 0.0, 1.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let v_raw = cross3(dir, ref_v);
        let v = scale3(v_raw, 1.0 / len3(v_raw).max(1e-6));
        let w = cross3(dir, v);
        let to_world = |local: [f64; 3]| -> [f64; 3] {
            add3(
                base_pos,
                add3(
                    scale3(dir, local[0]),
                    add3(scale3(v, local[1]), scale3(w, local[2])),
                ),
            )
        };

        let bond_len = if let Some(p) = parent_idx
            && let Some(pa) = self.atoms.get(p)
        {
            (f64::from(element_info(&pa.element).1) + 0.74).clamp(1.35, 2.2)
        } else {
            0.0
        };

        type LocalAtoms<'a> = Vec<(&'a str, [f64; 3])>;
        type LocalBonds = Vec<(usize, usize, u8)>;
        let (local_atoms, local_bonds): (LocalAtoms<'_>, LocalBonds) = match kind {
            FragmentKind::Methyl => (
                vec![
                    ("C", [bond_len, 0.0, 0.0]),
                    ("H", [bond_len + 0.36, 1.03, 0.0]),
                    ("H", [bond_len + 0.36, -0.51, 0.89]),
                    ("H", [bond_len + 0.36, -0.51, -0.89]),
                ],
                vec![(0, 1, 1), (0, 2, 1), (0, 3, 1)],
            ),
            FragmentKind::Hydroxyl => (
                vec![
                    ("O", [bond_len, 0.0, 0.0]),
                    ("H", [bond_len + 0.33, 0.91, 0.0]),
                ],
                vec![(0, 1, 1)],
            ),
            FragmentKind::Amino => (
                vec![
                    ("N", [bond_len, 0.0, 0.0]),
                    ("H", [bond_len + 0.34, 0.82, 0.45]),
                    ("H", [bond_len + 0.34, -0.82, 0.45]),
                ],
                vec![(0, 1, 1), (0, 2, 1)],
            ),
            FragmentKind::Carboxyl => (
                vec![
                    ("C", [bond_len, 0.0, 0.0]),
                    ("O", [bond_len + 0.62, 1.06, 0.0]),
                    ("O", [bond_len + 0.68, -1.16, 0.0]),
                    ("H", [bond_len + 1.62, -1.02, 0.0]),
                ],
                vec![(0, 1, 2), (0, 2, 1), (2, 3, 1)],
            ),
            FragmentKind::Phenyl => (
                vec![
                    ("C", [bond_len, 0.0, 0.0]),
                    ("C", [bond_len + 0.70, 1.21, 0.0]),
                    ("C", [bond_len + 2.09, 1.21, 0.0]),
                    ("C", [bond_len + 2.79, 0.0, 0.0]),
                    ("C", [bond_len + 2.09, -1.21, 0.0]),
                    ("C", [bond_len + 0.70, -1.21, 0.0]),
                    ("H", [bond_len + 0.16, 2.15, 0.0]),
                    ("H", [bond_len + 2.63, 2.15, 0.0]),
                    ("H", [bond_len + 3.87, 0.0, 0.0]),
                    ("H", [bond_len + 2.63, -2.15, 0.0]),
                    ("H", [bond_len + 0.16, -2.15, 0.0]),
                ],
                vec![
                    (0, 1, 2),
                    (1, 2, 1),
                    (2, 3, 2),
                    (3, 4, 1),
                    (4, 5, 2),
                    (5, 0, 1),
                    (1, 6, 1),
                    (2, 7, 1),
                    (3, 8, 1),
                    (4, 9, 1),
                    (5, 10, 1),
                ],
            ),
            FragmentKind::Trifluoromethyl => (
                vec![
                    ("C", [bond_len, 0.0, 0.0]),
                    ("F", [bond_len + 0.45, 1.26, 0.0]),
                    ("F", [bond_len + 0.45, -0.63, 1.09]),
                    ("F", [bond_len + 0.45, -0.63, -1.09]),
                ],
                vec![(0, 1, 1), (0, 2, 1), (0, 3, 1)],
            ),
            FragmentKind::Carbonyl => (
                vec![
                    ("C", [bond_len, 0.0, 0.0]),
                    ("O", [bond_len + 1.15, 0.0, 0.0]),
                ],
                vec![(0, 1, 3)],
            ),
            FragmentKind::Water => (
                vec![
                    ("O", [bond_len, 0.0, 0.0]),
                    ("H", [bond_len + 0.58, 0.76, 0.0]),
                    ("H", [bond_len + 0.58, -0.76, 0.0]),
                ],
                vec![(0, 1, 1), (0, 2, 1)],
            ),
            FragmentKind::Nitro => (
                vec![
                    ("N", [bond_len, 0.0, 0.0]),
                    ("O", [bond_len + 0.62, 1.06, 0.0]),
                    ("O", [bond_len + 0.62, -1.06, 0.0]),
                ],
                vec![(0, 1, 2), (0, 2, 1)],
            ),
            FragmentKind::Aldehyde => (
                vec![
                    ("C", [bond_len, 0.0, 0.0]),
                    ("O", [bond_len + 0.61, 1.05, 0.0]),
                    ("H", [bond_len + 0.55, -0.95, 0.0]),
                ],
                vec![(0, 1, 2), (0, 2, 1)],
            ),
            FragmentKind::Cyano => (
                vec![
                    ("C", [bond_len, 0.0, 0.0]),
                    ("N", [bond_len + 1.16, 0.0, 0.0]),
                ],
                vec![(0, 1, 3)],
            ),
            FragmentKind::Methoxy => (
                vec![
                    ("O", [bond_len, 0.0, 0.0]),
                    ("C", [bond_len + 0.55, 1.31, 0.0]),
                    ("H", [bond_len + 1.64, 1.28, 0.0]),
                    ("H", [bond_len + 0.21, 1.85, 0.89]),
                    ("H", [bond_len + 0.21, 1.85, -0.89]),
                ],
                vec![(0, 1, 1), (1, 2, 1), (1, 3, 1), (1, 4, 1)],
            ),
            FragmentKind::Cyclohexyl => {
                // Chair cyclohexane attached equatorially at C0.
                let atoms = vec![
                    ("C", [bond_len, 0.0, 0.0]),
                    ("C", [bond_len + 0.77, 1.26, 0.45]),
                    ("C", [bond_len + 2.28, 1.26, 0.0]),
                    ("C", [bond_len + 3.05, 0.0, 0.45]),
                    ("C", [bond_len + 2.28, -1.26, 0.0]),
                    ("C", [bond_len + 0.77, -1.26, 0.45]),
                    ("H", [bond_len - 0.10, 0.0, -1.08]),
                    ("H", [bond_len + 0.48, 2.16, -0.08]),
                    ("H", [bond_len + 0.67, 1.32, 1.54]),
                    ("H", [bond_len + 2.57, 2.16, 0.53]),
                    ("H", [bond_len + 2.38, 1.32, -1.09]),
                    ("H", [bond_len + 4.12, 0.0, 0.24]),
                    ("H", [bond_len + 2.95, 0.0, 1.54]),
                    ("H", [bond_len + 2.57, -2.16, 0.53]),
                    ("H", [bond_len + 2.38, -1.32, -1.09]),
                    ("H", [bond_len + 0.48, -2.16, -0.08]),
                    ("H", [bond_len + 0.67, -1.32, 1.54]),
                ];
                let bonds = vec![
                    (0, 1, 1),
                    (1, 2, 1),
                    (2, 3, 1),
                    (3, 4, 1),
                    (4, 5, 1),
                    (5, 0, 1),
                    (0, 6, 1),
                    (1, 7, 1),
                    (1, 8, 1),
                    (2, 9, 1),
                    (2, 10, 1),
                    (3, 11, 1),
                    (3, 12, 1),
                    (4, 13, 1),
                    (4, 14, 1),
                    (5, 15, 1),
                    (5, 16, 1),
                ];
                (atoms, bonds)
            }
            FragmentKind::Cyclopentyl => {
                let mut atoms = Vec::with_capacity(14);
                let mut bonds = Vec::with_capacity(14);
                let r = 1.30;
                for k in 0..5_usize {
                    let th = (k as f64) * std::f64::consts::TAU / 5.0;
                    let x = bond_len + r * (1.0 - th.cos());
                    let y = r * th.sin();
                    let z = if k == 2 { 0.28 } else { 0.0 };
                    atoms.push(("C", [x, y, z]));
                }
                for k in 0..5_usize {
                    bonds.push((k, (k + 1) % 5, 1));
                }
                for k in 0..5_usize {
                    let th = (k as f64) * std::f64::consts::TAU / 5.0;
                    let cx = bond_len + r * (1.0 - th.cos());
                    let cy = r * th.sin();
                    let cz = if k == 2 { 0.28 } else { 0.0 };
                    let ox = -th.cos();
                    let oy = th.sin();
                    if k == 0 {
                        let h = atoms.len();
                        atoms.push(("H", [cx, cy, cz + 1.08]));
                        bonds.push((0, h, 1));
                    } else {
                        let h1 = atoms.len();
                        atoms.push(("H", [cx + 0.65 * ox, cy + 0.65 * oy, cz + 0.88]));
                        let h2 = atoms.len();
                        atoms.push(("H", [cx + 0.65 * ox, cy + 0.65 * oy, cz - 0.88]));
                        bonds.push((k, h1, 1));
                        bonds.push((k, h2, 1));
                    }
                }
                (atoms, bonds)
            }
            FragmentKind::Pyridyl => (
                vec![
                    ("C", [bond_len, 0.0, 0.0]),
                    ("C", [bond_len + 0.70, 1.21, 0.0]),
                    ("C", [bond_len + 2.09, 1.19, 0.0]),
                    ("N", [bond_len + 2.75, 0.0, 0.0]),
                    ("C", [bond_len + 2.09, -1.19, 0.0]),
                    ("C", [bond_len + 0.70, -1.21, 0.0]),
                    ("H", [bond_len + 0.16, 2.15, 0.0]),
                    ("H", [bond_len + 2.63, 2.13, 0.0]),
                    ("H", [bond_len + 2.63, -2.13, 0.0]),
                    ("H", [bond_len + 0.16, -2.15, 0.0]),
                ],
                vec![
                    (0, 1, 2),
                    (1, 2, 1),
                    (2, 3, 2),
                    (3, 4, 1),
                    (4, 5, 2),
                    (5, 0, 1),
                    (1, 6, 1),
                    (2, 7, 1),
                    (4, 8, 1),
                    (5, 9, 1),
                ],
            ),
            FragmentKind::Naphthyl => (
                vec![
                    ("C", [bond_len, 0.0, 0.0]),
                    ("C", [bond_len + 0.70, 1.21, 0.0]),
                    ("C", [bond_len + 2.10, 1.21, 0.0]),
                    ("C", [bond_len + 2.80, 0.0, 0.0]),
                    ("C", [bond_len + 2.10, -1.21, 0.0]),
                    ("C", [bond_len + 0.70, -1.21, 0.0]),
                    ("C", [bond_len + 4.20, 0.0, 0.0]),
                    ("C", [bond_len + 4.90, -1.21, 0.0]),
                    ("C", [bond_len + 4.20, -2.42, 0.0]),
                    ("C", [bond_len + 2.80, -2.42, 0.0]),
                    ("H", [bond_len + 0.16, 2.15, 0.0]),
                    ("H", [bond_len + 2.64, 2.15, 0.0]),
                    ("H", [bond_len + 0.16, -2.15, 0.0]),
                    ("H", [bond_len + 4.74, 0.94, 0.0]),
                    ("H", [bond_len + 5.98, -1.21, 0.0]),
                    ("H", [bond_len + 4.74, -3.36, 0.0]),
                    ("H", [bond_len + 2.26, -3.36, 0.0]),
                ],
                vec![
                    (0, 1, 2),
                    (1, 2, 1),
                    (2, 3, 2),
                    (3, 4, 1),
                    (4, 5, 2),
                    (5, 0, 1),
                    (3, 6, 1),
                    (6, 7, 2),
                    (7, 8, 1),
                    (8, 9, 2),
                    (9, 4, 1),
                    (1, 10, 1),
                    (2, 11, 1),
                    (5, 12, 1),
                    (6, 13, 1),
                    (7, 14, 1),
                    (8, 15, 1),
                    (9, 16, 1),
                ],
            ),
            FragmentKind::Indolyl => (
                vec![
                    ("C", [bond_len, 0.0, 0.0]),
                    ("C", [bond_len + 0.85, 1.07, 0.0]),
                    ("N", [bond_len + 2.16, 0.65, 0.0]),
                    ("C", [bond_len + 2.16, -0.73, 0.0]),
                    ("C", [bond_len + 0.85, -1.14, 0.0]),
                    ("C", [bond_len + 3.36, -1.44, 0.0]),
                    ("C", [bond_len + 3.36, -2.83, 0.0]),
                    ("C", [bond_len + 2.16, -3.53, 0.0]),
                    ("C", [bond_len + 0.96, -2.83, 0.0]),
                    ("H", [bond_len + 0.56, 2.11, 0.0]),
                    ("H", [bond_len + 2.98, 1.24, 0.0]),
                    ("H", [bond_len + 4.29, -0.90, 0.0]),
                    ("H", [bond_len + 4.29, -3.37, 0.0]),
                    ("H", [bond_len + 2.16, -4.61, 0.0]),
                    ("H", [bond_len + 0.02, -3.37, 0.0]),
                ],
                vec![
                    (0, 1, 2),
                    (1, 2, 1),
                    (2, 3, 1),
                    (3, 4, 2),
                    (4, 0, 1),
                    (3, 5, 1),
                    (5, 6, 2),
                    (6, 7, 1),
                    (7, 8, 2),
                    (8, 4, 1),
                    (1, 9, 1),
                    (2, 10, 1),
                    (5, 11, 1),
                    (6, 12, 1),
                    (7, 13, 1),
                    (8, 14, 1),
                ],
            ),
            FragmentKind::Ammonia => (
                vec![
                    ("N", [bond_len, 0.0, 0.0]),
                    ("H", [bond_len + 0.38, 0.94, 0.0]),
                    ("H", [bond_len + 0.38, -0.47, 0.81]),
                    ("H", [bond_len + 0.38, -0.47, -0.81]),
                ],
                vec![(0, 1, 1), (0, 2, 1), (0, 3, 1)],
            ),
            FragmentKind::Cp => {
                let mut atoms = Vec::with_capacity(10);
                let mut bonds = Vec::with_capacity(10);
                let r_c = 1.21;
                let r_h = 2.28;
                for k in 0..5 {
                    let th = f64::from(k) * std::f64::consts::TAU / 5.0;
                    atoms.push(("C", [bond_len, r_c * th.cos(), r_c * th.sin()]));
                }
                for k in 0..5 {
                    let th = f64::from(k) * std::f64::consts::TAU / 5.0;
                    atoms.push(("H", [bond_len, r_h * th.cos(), r_h * th.sin()]));
                }
                for k in 0..5 {
                    bonds.push((k, (k + 1) % 5, if k % 2 == 0 { 2 } else { 1 }));
                    bonds.push((k, k + 5, 1));
                }
                (atoms, bonds)
            }
            FragmentKind::PMe3 => {
                let mut atoms = vec![("P", [bond_len, 0.0, 0.0])];
                let mut bonds = Vec::new();
                for k in 0..3 {
                    let th = f64::from(k) * std::f64::consts::TAU / 3.0;
                    let c_idx = atoms.len();
                    let cx = bond_len + 0.82;
                    let cy = 1.65 * th.cos();
                    let cz = 1.65 * th.sin();
                    atoms.push(("C", [cx, cy, cz]));
                    bonds.push((0, c_idx, 1));
                    for h in 0..3 {
                        let a = th + f64::from(h) * std::f64::consts::TAU / 3.0;
                        let h_idx = atoms.len();
                        atoms.push(("H", [cx + 0.55, cy + 0.88 * a.cos(), cz + 0.88 * a.sin()]));
                        bonds.push((c_idx, h_idx, 1));
                    }
                }
                (atoms, bonds)
            }
            FragmentKind::Bipy => (
                vec![
                    ("N", [bond_len, 1.32, 0.0]),
                    ("C", [bond_len + 0.67, 2.48, 0.0]),
                    ("C", [bond_len + 2.06, 2.52, 0.0]),
                    ("C", [bond_len + 2.78, 1.32, 0.0]),
                    ("C", [bond_len + 2.08, 0.12, 0.0]),
                    ("C", [bond_len + 0.70, 0.14, 0.0]),
                    ("N", [bond_len, -1.32, 0.0]),
                    ("C", [bond_len + 0.67, -2.48, 0.0]),
                    ("C", [bond_len + 2.06, -2.52, 0.0]),
                    ("C", [bond_len + 2.78, -1.32, 0.0]),
                    ("C", [bond_len + 2.08, -0.12, 0.0]),
                    ("C", [bond_len + 0.70, -0.14, 0.0]),
                ],
                vec![
                    (0, 1, 2),
                    (1, 2, 1),
                    (2, 3, 2),
                    (3, 4, 1),
                    (4, 5, 2),
                    (5, 0, 1),
                    (6, 7, 2),
                    (7, 8, 1),
                    (8, 9, 2),
                    (9, 10, 1),
                    (10, 11, 2),
                    (11, 6, 1),
                    (5, 11, 1),
                ],
            ),
        };

        let base_idx = self.atoms.len();
        for (i, (sym, loc)) in local_atoms.into_iter().enumerate() {
            let attach_parent = if i == 0 { parent_idx } else { None };
            self.add_atom(sym, to_world(loc), attach_parent);
        }
        for (a, b, order) in local_bonds {
            self.bonds
                .push(Bond3::normalized(base_idx + a, base_idx + b, order));
        }
        // When placed freely in empty space (no parent atom), cap the attachment valence with H
        // so the user gets a complete neutral molecule.
        if parent_idx.is_none()
            && !matches!(
                kind,
                FragmentKind::Carbonyl
                    | FragmentKind::Water
                    | FragmentKind::Ammonia
                    | FragmentKind::Cp
                    | FragmentKind::PMe3
                    | FragmentKind::Bipy
            )
            && let Some(root) = self.atoms.get(base_idx).cloned()
        {
            let h_len = Self::ideal_attach_distance(&root.element, "H", 1);
            let cap_pos = add3(root.xyz, scale3(dir, -h_len));
            self.add_atom("H", cap_pos, Some(base_idx));
        }
        base_idx
    }

    pub(super) fn bake_supercell(&mut self, repeat: [u8; 3]) -> Result<usize, String> {
        let Some(cell) = self.cell else {
            return Err("Enable a periodic unit cell before baking a supercell.".into());
        };
        let r = repeat.map(|v| v.clamp(1, 6));
        let factor = usize::from(r[0]) * usize::from(r[1]) * usize::from(r[2]);
        if factor <= 1 {
            return Err("Set supercell repeats above 1×1×1 to bake.".into());
        }
        let target_count = self.atoms.len().saturating_mul(factor);
        if target_count > MAX_STUDIO_ATOMS {
            return Err(format!(
                "Supercell would have {target_count} atoms (limit {MAX_STUDIO_ATOMS})."
            ));
        }
        let base_atoms = self.atoms.clone();
        let mut new_atoms = Vec::with_capacity(target_count);
        for ix in 0..r[0] {
            for iy in 0..r[1] {
                for iz in 0..r[2] {
                    let shift = cell.cartesian([f64::from(ix), f64::from(iy), f64::from(iz)]);
                    let is_origin = ix == 0 && iy == 0 && iz == 0;
                    for atom in &base_atoms {
                        new_atoms.push(Atom3 {
                            element: atom.element.clone(),
                            xyz: add3(atom.xyz, shift),
                            charge: atom.charge,
                            source: if is_origin { atom.source } else { None },
                            label: atom.label.clone(),
                            frozen: atom.frozen,
                            magmom: atom.magmom,
                            isotope: atom.isotope,
                        });
                    }
                }
            }
        }
        self.atoms = new_atoms;
        self.display_formula = None;
        self.cell = Some(cell.scaled(r));
        self.detect_bonds();
        self.notes.push(format!(
            "Baked {}×{}×{} supercell ({} atoms).",
            r[0],
            r[1],
            r[2],
            self.atoms.len()
        ));
        Ok(self.atoms.len())
    }

    /// Lattice-compatible Miller-index `(h k l)` slab cleaver using an exact unimodular
    /// integer surface basis `(v1, v2, u3)` so lateral seams tile cleanly for any `(h, k, l)`.
    pub(super) fn cleave_miller_slab(
        &mut self,
        h: i32,
        k: i32,
        l: i32,
        layers: u8,
        vacuum_angstrom: f64,
    ) -> Result<usize, String> {
        let Some(cell) = self.cell else {
            return Err("Enable a periodic crystal cell before cleaving a surface slab.".into());
        };
        let g_all = gcd_i64(gcd_i64(i64::from(h), i64::from(k)), i64::from(l));
        if g_all == 0 {
            return Err("Miller indices (h, k, l) cannot all be zero.".into());
        }
        let (hr, kr, lr) = (
            i64::from(h) / g_all,
            i64::from(k) / g_all,
            i64::from(l) / g_all,
        );
        let recip = cell
            .reciprocal()
            .ok_or_else(|| "Degenerate unit cell.".to_owned())?;
        let n_vec = add3(
            scale3(recip[0], hr as f64),
            add3(scale3(recip[1], kr as f64), scale3(recip[2], lr as f64)),
        );
        let n_len = len3(n_vec);
        if n_len < 1e-6 {
            return Err("Invalid Miller plane normal.".into());
        }
        let n_hat = scale3(n_vec, 1.0 / n_len);
        let d_hkl = std::f64::consts::TAU / n_len;
        if !d_hkl.is_finite() || d_hkl < 1e-4 {
            return Err("Interplanar spacing is too small to cleave.".into());
        }
        let n_layers = layers.clamp(1, 12);
        let slab_thick = d_hkl * f64::from(n_layers);
        let vac = vacuum_angstrom.clamp(4.0, 30.0);

        // Construct unimodular integer triple (v1, v2, u3) where v1 and v2 span the (h k l)
        // plane and u3 advances by exactly one primitive d_hkl step along the surface normal.
        let (iv1, iv2, iu3) = miller_plane_unimodular_basis(hr, kr, lr)?;
        let raw_t1 = cell.cartesian([iv1[0] as f64, iv1[1] as f64, iv1[2] as f64]);
        let raw_t2 = cell.cartesian([iv2[0] as f64, iv2[1] as f64, iv2[2] as f64]);
        let u3_cart = cell.cartesian([iu3[0] as f64, iu3[1] as f64, iu3[2] as f64]);
        let (t1, mut t2) = gauss_reduce_2d(raw_t1, raw_t2);
        if len3(cross3(t1, t2)) < 1e-6 * len3(t1) * len3(t2) {
            return Err("Degenerate surface spanning basis.".into());
        }

        // Ensure right-handed frame with surface normal pointing +z.
        if dot3(cross3(t1, t2), n_hat) < 0.0 {
            t2 = scale3(t2, -1.0);
        }

        // Orthonormal display basis: e_x along t1, e_z along n_hat, e_y = e_z × e_x.
        let ex = scale3(t1, 1.0 / len3(t1).max(1e-6));
        let ez = n_hat;
        let ey = cross3(ez, ex);
        let a_vec = [dot3(t1, ex), dot3(t1, ey), 0.0];
        let b_vec = [dot3(t2, ex), dot3(t2, ey), 0.0];
        let c_vec = [0.0, 0.0, slab_thick + vac];
        let new_cell = Lattice {
            vectors: [a_vec, b_vec, c_vec],
        };

        // Enumerate exact periodic images along u3 (since det([v1, v2, u3]) = ±1, every bulk
        // lattice translation decomposes uniquely into in-plane repeats plus n3 * u3).
        let z_eps = (d_hkl * 1e-3).min(1e-3);
        let dup_tol = (d_hkl * 0.25).clamp(1e-3, 0.35);
        let mut slab_atoms: Vec<Atom3> = Vec::new();
        for atom in &self.atoms {
            let layer_f = dot3(atom.xyz, ez) / d_hkl;
            let n3_start = (-layer_f).floor() as i64 - 1;
            let n3_end = (f64::from(n_layers) - layer_f).ceil() as i64 + 1;
            for n3 in n3_start..=n3_end {
                let p = add3(atom.xyz, scale3(u3_cart, n3 as f64));
                let local = [dot3(p, ex), dot3(p, ey), dot3(p, ez)];
                if local[2] < -z_eps || local[2] >= slab_thick - z_eps {
                    continue;
                }
                let Some(mut frac) = new_cell.fractional(local) else {
                    continue;
                };
                frac[0] = frac[0].rem_euclid(1.0);
                frac[1] = frac[1].rem_euclid(1.0);
                let cart_xy = new_cell.cartesian([frac[0], frac[1], 0.0]);
                let z_rel = local[2].max(0.0);
                let candidate = [cart_xy[0], cart_xy[1], z_rel + vac * 0.5];
                let dup = slab_atoms
                    .iter()
                    .any(|a| len3(new_cell.minimum_image(a.xyz, candidate)) < dup_tol);
                if !dup {
                    if slab_atoms.len() >= MAX_STUDIO_ATOMS {
                        return Err(format!(
                            "Cleaved slab exceeds the {MAX_STUDIO_ATOMS}-atom limit; reduce layers or bulk cell size."
                        ));
                    }
                    slab_atoms.push(Atom3 {
                        element: atom.element.clone(),
                        xyz: candidate,
                        charge: atom.charge,
                        source: None,
                        label: atom.label.clone(),
                        frozen: z_rel < d_hkl - z_eps,
                        magmom: atom.magmom,
                        isotope: atom.isotope,
                    });
                }
            }
        }
        if slab_atoms.is_empty() {
            return Err("No atoms landed inside that slab slice — try increasing layers.".into());
        }
        // Replication, deduplication and the new vacuum gap break bulk site mappings.
        if !self.constraints.is_empty() {
            self.constraints.clear();
            self.notes.push(CLEAVE_CONSTRAINT_NOTICE.into());
        }
        self.atoms = slab_atoms;
        self.display_formula = None;
        self.cell = Some(new_cell);
        self.space_group = Some(format!("({hr}{kr}{lr}) slab"));
        self.name = format!("{} ({hr}{kr}{lr}) slab", self.formula_unicode());
        self.detect_bonds();
        Ok(self.atoms.len())
    }

    pub(super) fn add_vacuum_slab(
        &mut self,
        axis: usize,
        vacuum_angstrom: f64,
    ) -> Result<(), String> {
        let Some(mut cell) = self.cell else {
            return Err("Enable a periodic unit cell to add vacuum.".into());
        };
        if axis > 2 || !vacuum_angstrom.is_finite() || vacuum_angstrom <= 0.0 {
            return Err("Vacuum thickness must be positive.".into());
        }
        let Some(vec) = cell.vectors.get_mut(axis) else {
            return Err("Invalid lattice axis.".into());
        };
        let current_len = len3(*vec);
        if current_len < 1e-6 {
            return Err("Degenerate lattice vector.".into());
        }
        let dir = scale3(*vec, 1.0 / current_len);
        let new_len = current_len + vacuum_angstrom;
        *vec = scale3(dir, new_len);
        let shift = scale3(dir, vacuum_angstrom * 0.5);
        for atom in &mut self.atoms {
            atom.xyz = add3(atom.xyz, shift);
        }
        self.cell = Some(cell);
        self.detect_bonds();
        Ok(())
    }

    /// Wrap into the current or a reduced basis. When just one endpoint
    /// wraps, the image index must change to keep the same physical bond.
    pub(super) fn wrap_into_cell(&mut self, cell: Lattice) -> Result<(), String> {
        let old = self
            .cell
            .ok_or("Enable a periodic unit cell before wrapping.")?;
        let fractional = |xyz| cell.fractional(xyz).ok_or("Degenerate unit cell.");
        let mut wrapped = Vec::with_capacity(self.atoms.len());
        for atom in &self.atoms {
            let frac = fractional(atom.xyz)?;
            let shift = frac.map(|f| (f + 1e-6).floor());
            let xyz = cell.cartesian(sub3(frac, shift).map(|f| f.max(0.)));
            wrapped.push((xyz, shift));
        }
        let mut crossings = Vec::with_capacity(self.crossings.len());
        let mut direct = Vec::new();
        for edge in &self.crossings {
            let (Some(&(_, a)), Some(&(_, b))) = (wrapped.get(edge.a), wrapped.get(edge.b)) else {
                return Err("Invalid crystal bond.".into());
            };
            let offset = fractional(old.cartesian(edge.image.map(f64::from)))?;
            let image = add3(offset, sub3(b, a)).map(f64::round);
            if image.iter().any(|x| x.abs() > 3.) {
                return Err(
                    "Wrapping would move a bonded image beyond the supported cell range.".into(),
                );
            }
            let mut image = image.map(|x| x as i8);
            if image == [0; 3] {
                direct.push(Bond3::normalized(edge.a, edge.b, 1));
            } else {
                if edge.a == edge.b && image < [0; 3] {
                    image = image.map(|n| -n);
                }
                crossings.push(ImageBond { image, ..*edge });
            }
        }
        for (atom, (xyz, _)) in self.atoms.iter_mut().zip(wrapped) {
            atom.xyz = xyz;
        }
        self.cell = Some(cell);
        self.crossings = crossings;
        self.bonds.extend(direct);
        self.normalize_bonds();
        Ok(())
    }

    pub(super) fn center_in_cell_or_origin(&mut self) {
        if self.atoms.is_empty() {
            return;
        }
        let n = self.atoms.len() as f64;
        let mean = self.atoms.iter().fold([0.0; 3], |acc, a| add3(acc, a.xyz));
        let centroid = scale3(mean, 1.0 / n);
        let target = self.cell.map_or([0.0; 3], |c| c.center());
        let shift = sub3(target, centroid);
        for atom in &mut self.atoms {
            atom.xyz = add3(atom.xyz, shift);
        }
    }

    pub(super) fn enable_default_cell(&mut self) {
        if self.cell.is_some() {
            return;
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for atom in &self.atoms {
            lo = [
                lo[0].min(atom.xyz[0]),
                lo[1].min(atom.xyz[1]),
                lo[2].min(atom.xyz[2]),
            ];
            hi = [
                hi[0].max(atom.xyz[0]),
                hi[1].max(atom.xyz[1]),
                hi[2].max(atom.xyz[2]),
            ];
        }
        let span = if self.atoms.is_empty() {
            [10.0; 3]
        } else {
            [
                (hi[0] - lo[0] + 6.0).max(8.0),
                (hi[1] - lo[1] + 6.0).max(8.0),
                (hi[2] - lo[2] + 6.0).max(8.0),
            ]
        };
        self.cell = Some(Lattice {
            vectors: [
                [span[0], 0.0, 0.0],
                [0.0, span[1], 0.0],
                [0.0, 0.0, span[2]],
            ],
        });
        self.space_group = Some("P1".into());
        self.center_in_cell_or_origin();
    }

    pub(super) fn add_atom(
        &mut self,
        element: &str,
        xyz: [f64; 3],
        bond_to: Option<usize>,
    ) -> usize {
        self.display_formula = None;
        let idx = self.atoms.len();
        self.atoms.push(Atom3 {
            element: clean_element(element),
            xyz,
            charge: 0,
            source: None,
            label: String::new(),
            frozen: false,
            magmom: 0.0,
            isotope: None,
        });
        if let Some(parent) = bond_to
            && parent < idx
        {
            self.bonds.push(Bond3 {
                a: parent,
                b: idx,
                order: 1,
            });
        }
        idx
    }

    pub(super) fn cycle_bond_order(&mut self, a: usize, b: usize) -> u8 {
        if a == b || a >= self.atoms.len() || b >= self.atoms.len() {
            return 1;
        }
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        if let Some(existing) = self.bonds.iter_mut().find(|bond| bond.connects(lo, hi)) {
            existing.a = lo;
            existing.b = hi;
            existing.order = (existing.order % 3) + 1;
            existing.order
        } else {
            self.bonds.push(Bond3::normalized(lo, hi, 1));
            1
        }
    }

    /// Idempotently set the bond order between `a` and `b` (never toggles matching orders).
    pub(super) fn set_bond_order(&mut self, a: usize, b: usize, order: u8) {
        if a == b || a >= self.atoms.len() || b >= self.atoms.len() {
            return;
        }
        let clamped = order.clamp(1, 3);
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        if let Some(existing) = self.bonds.iter_mut().find(|bond| bond.connects(lo, hi)) {
            existing.a = lo;
            existing.b = hi;
            existing.order = clamped;
        } else {
            self.bonds.push(Bond3::normalized(lo, hi, clamped));
        }
    }

    #[cfg(test)]
    pub(super) fn toggle_or_set_bond(&mut self, a: usize, b: usize, order: u8) {
        if a == b || a >= self.atoms.len() || b >= self.atoms.len() {
            return;
        }
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        if let Some(existing) = self.bonds.iter_mut().find(|bond| bond.connects(lo, hi)) {
            existing.a = lo;
            existing.b = hi;
            if existing.order == order {
                existing.order = (existing.order % 3) + 1;
            } else {
                existing.order = order.clamp(1, 3);
            }
        } else {
            self.bonds.push(Bond3::normalized(lo, hi, order));
        }
    }

    pub(super) fn remove_bond(&mut self, a: usize, b: usize) {
        self.bonds.retain(|bond| !bond.connects(a, b));
        self.crossings
            .retain(|edge| (edge.a, edge.b) != (a, b) && (edge.a, edge.b) != (b, a));
    }

    pub(super) fn delete_atoms(&mut self, indices: &[usize]) {
        if indices.is_empty() {
            return;
        }
        self.display_formula = None;
        let mut keep = vec![true; self.atoms.len()];
        for &idx in indices {
            if let Some(slot) = keep.get_mut(idx) {
                *slot = false;
            }
        }
        let mut remap = vec![None; self.atoms.len()];
        let mut new_atoms = Vec::with_capacity(self.atoms.len());
        for (old_idx, atom) in self.atoms.iter().enumerate() {
            if keep.get(old_idx).copied().unwrap_or(false) {
                if let Some(slot) = remap.get_mut(old_idx) {
                    *slot = Some(new_atoms.len());
                }
                new_atoms.push(atom.clone());
            }
        }
        let new_bonds = self
            .bonds
            .iter()
            .filter_map(|bond| {
                let a = remap.get(bond.a).copied().flatten()?;
                let b = remap.get(bond.b).copied().flatten()?;
                let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                Some(Bond3 {
                    a: lo,
                    b: hi,
                    order: bond.order,
                })
            })
            .collect();
        self.crossings.retain_mut(|edge| {
            let (Some(&Some(a)), Some(&Some(b))) = (remap.get(edge.a), remap.get(edge.b)) else {
                return false;
            };
            edge.a = a;
            edge.b = b;
            true
        });
        let new_constraints = self
            .constraints
            .iter()
            .filter_map(|c| {
                let mapped: Option<Vec<usize>> = c
                    .atoms
                    .iter()
                    .map(|&old| remap.get(old).copied().flatten())
                    .collect();
                Some(InternalConstraint {
                    atoms: mapped?,
                    scan: c.scan,
                })
            })
            .collect();
        self.atoms = new_atoms;
        self.bonds = new_bonds;
        self.constraints = new_constraints;
    }

    pub(super) fn substitute_atoms(&mut self, indices: &[usize], element: &str) {
        self.display_formula = None;
        let sym = clean_element(element);
        for &idx in indices {
            if let Some(atom) = self.atoms.get_mut(idx) {
                atom.element = sym.clone();
            }
        }
    }

    pub(super) fn toggle_freeze_atoms(&mut self, indices: &[usize]) -> bool {
        let any_unfrozen = indices
            .iter()
            .any(|&i| self.atoms.get(i).is_some_and(|a| !a.frozen));
        for &idx in indices {
            if let Some(atom) = self.atoms.get_mut(idx) {
                atom.frozen = any_unfrozen;
            }
        }
        any_unfrozen
    }

    pub(super) fn add_hydrogens(&mut self) -> usize {
        self.display_formula = None;
        let orig_len = self.atoms.len();
        let mut added = 0usize;
        for i in 0..orig_len {
            let Some(atom) = self.atoms.get(i).cloned() else {
                continue;
            };
            let target_valence: i32 = match atom.element.as_str() {
                "C" | "Si" => 4,
                "N" | "P" => 3,
                "O" | "S" => 2,
                "B" => 3,
                _ => continue,
            };
            let bond_order_sum: i32 = self
                .bonds
                .iter()
                .filter(|b| b.a == i || b.b == i)
                .map(|b| i32::from(b.order))
                .sum();
            let missing = (target_valence - bond_order_sum).max(0) as usize;
            if missing == 0 {
                continue;
            }
            let neighbor_dirs: Vec<[f64; 3]> = self
                .bonds
                .iter()
                .filter_map(|b| {
                    let other = if b.a == i {
                        b.b
                    } else if b.b == i {
                        b.a
                    } else {
                        return None;
                    };
                    let other_pos = self.atoms.get(other)?.xyz;
                    let d = sub3(other_pos, atom.xyz);
                    let l = len3(d);
                    (l > 1e-6).then(|| scale3(d, 1.0 / l))
                })
                .collect();
            let bond_len = match atom.element.as_str() {
                "O" => 0.97,
                "N" => 1.01,
                "S" => 1.34,
                "Si" => 1.48,
                _ => 1.09,
            };
            let dirs = open_directions(&neighbor_dirs, missing);
            for dir in dirs {
                let pos = add3(atom.xyz, scale3(dir, bond_len));
                self.add_atom("H", pos, Some(i));
                added += 1;
            }
        }
        added
    }

    pub(super) fn remove_hydrogens(&mut self) -> usize {
        let h_indices: Vec<usize> = self
            .atoms
            .iter()
            .enumerate()
            .filter_map(|(i, a)| (a.element == "H").then_some(i))
            .collect();
        let count = h_indices.len();
        self.delete_atoms(&h_indices);
        count
    }

    /// Validates that every atom carries a recognized periodic-table symbol (Z = 1..=118).
    pub(super) fn validate_elements(&self) -> Result<(), String> {
        for (i, atom) in self.atoms.iter().enumerate() {
            if lookup_atomic_number(&atom.element).is_none() {
                return Err(format!(
                    "Unsupported element `{}` on atom #{}",
                    atom.element,
                    i + 1
                ));
            }
        }
        Ok(())
    }

    /// Duplicate selected atoms (and any internal bonds between them), shifted by `shift` (Å).
    pub(super) fn duplicate_atoms(&mut self, indices: &[usize], shift: [f64; 3]) -> Vec<usize> {
        if indices.is_empty() || self.atoms.len() + indices.len() > MAX_STUDIO_ATOMS {
            return Vec::new();
        }
        self.display_formula = None;
        let mut old_to_new: BTreeMap<usize, usize> = BTreeMap::new();
        let mut created = Vec::with_capacity(indices.len());
        for &old_idx in indices {
            if old_to_new.contains_key(&old_idx) {
                continue;
            }
            if let Some(atom) = self.atoms.get(old_idx).cloned() {
                let new_idx = self.atoms.len();
                self.atoms.push(Atom3 {
                    element: atom.element,
                    xyz: add3(atom.xyz, shift),
                    charge: atom.charge,
                    source: None,
                    label: atom.label,
                    frozen: atom.frozen,
                    magmom: atom.magmom,
                    isotope: atom.isotope,
                });
                old_to_new.insert(old_idx, new_idx);
                created.push(new_idx);
            }
        }
        let mut new_bonds = Vec::new();
        for bond in &self.bonds {
            if let (Some(&na), Some(&nb)) = (old_to_new.get(&bond.a), old_to_new.get(&bond.b)) {
                new_bonds.push(Bond3::normalized(na, nb, bond.order));
            }
        }
        self.bonds.extend(new_bonds);
        created
    }

    /// Rigidly rotate selected atoms around their geometric centroid by `angle_deg` around `axis`.
    pub(super) fn rotate_atoms(&mut self, indices: &[usize], axis: [f64; 3], angle_deg: f64) {
        let axis_len = len3(axis);
        if indices.is_empty() || axis_len < 1e-8 || !angle_deg.is_finite() {
            return;
        }
        let mut sum = [0.0; 3];
        let mut count = 0_usize;
        for &idx in indices {
            if let Some(a) = self.atoms.get(idx) {
                sum = add3(sum, a.xyz);
                count += 1;
            }
        }
        if count == 0 {
            return;
        }
        let center = scale3(sum, 1.0 / (count as f64));
        let u = scale3(axis, 1.0 / axis_len);
        let rad = angle_deg.to_radians();
        for &idx in indices {
            if let Some(atom) = self.atoms.get_mut(idx) {
                let rel = sub3(atom.xyz, center);
                atom.xyz = add3(center, rotate_around_axis(rel, u, rad));
            }
        }
    }

    /// Compute a depth-2 graph signature for a substituent branch starting at `start` (not crossing `blocked`),
    /// used to verify that a 4-coordinate atom actually has four distinct substituents (a real stereocenter).
    fn substituent_signature(&self, start: usize, blocked: usize) -> String {
        let Some(root) = self.atoms.get(start) else {
            return String::new();
        };
        let mut child_sigs: Vec<String> = self
            .bonds
            .iter()
            .filter_map(|b| {
                let nb = if b.a == start {
                    b.b
                } else if b.b == start {
                    b.a
                } else {
                    return None;
                };
                if nb == blocked {
                    return None;
                }
                let el = self.atoms.get(nb).map_or("?", |a| a.element.as_str());
                let iso = self.atoms.get(nb).and_then(|a| a.isotope).unwrap_or(0);
                let mut grand: Vec<String> = self
                    .bonds
                    .iter()
                    .filter_map(|b2| {
                        let nb2 = if b2.a == nb {
                            b2.b
                        } else if b2.b == nb {
                            b2.a
                        } else {
                            return None;
                        };
                        if nb2 == start {
                            return None;
                        }
                        let el2 = self.atoms.get(nb2).map_or("?", |a| a.element.as_str());
                        Some(format!("{}:{el2}", b2.order))
                    })
                    .collect();
                grand.sort();
                Some(format!("{}:{el}:{iso}({})", b.order, grand.join(",")))
            })
            .collect();
        child_sigs.sort();
        let iso = root.isotope.unwrap_or(0);
        format!("{}:{iso}[{}]", root.element, child_sigs.join(";"))
    }

    /// True iff `center_idx` is a genuine 4-coordinate tetrahedral stereocenter with 4 distinct substituents.
    pub(super) fn is_tetrahedral_stereocenter(&self, center_idx: usize) -> bool {
        let neighbors: Vec<usize> = self
            .bonds
            .iter()
            .filter_map(|b| {
                if b.a == center_idx {
                    Some(b.b)
                } else if b.b == center_idx {
                    Some(b.a)
                } else {
                    None
                }
            })
            .collect();
        if neighbors.len() != 4 {
            return false;
        }
        let sigs: std::collections::BTreeSet<String> = neighbors
            .iter()
            .map(|&nb| self.substituent_signature(nb, center_idx))
            .collect();
        sigs.len() == 4
    }

    /// Invert a verified tetrahedral stereocenter (GaussView Invert Chiral Center) by reflecting two
    /// non-ring, non-frozen substituent groups across the plane spanned by the center and its other two neighbors.
    pub(super) fn invert_stereocenter(&mut self, center_idx: usize) -> Result<(), String> {
        if !self.is_tetrahedral_stereocenter(center_idx) {
            return Err("Selected atom is not a 4-distinct-substituent stereocenter".into());
        }
        let Some(center_xyz) = self.atoms.get(center_idx).map(|a| a.xyz) else {
            return Err("Center atom not found".into());
        };
        let neighbors: Vec<usize> = self
            .bonds
            .iter()
            .filter_map(|b| {
                if b.a == center_idx {
                    Some(b.b)
                } else if b.b == center_idx {
                    Some(b.a)
                } else {
                    None
                }
            })
            .collect();
        let mut frags: Vec<(usize, Vec<usize>)> = neighbors
            .iter()
            .map(|&nb| (nb, self.connected_fragment(nb, center_idx)))
            .collect();
        // Sort by fragment size so the two smallest (acyclic) substituents are reflected.
        frags.sort_by_key(|(_, f)| f.len());
        let (Some(&(n0, ref f0)), Some(&(n1, ref f1)), Some(&(n2, _)), Some(&(n3, _))) =
            (frags.first(), frags.get(1), frags.get(2), frags.get(3))
        else {
            return Err("Insufficient neighbors".into());
        };
        // Reject ring-coupled branches (if f0 or f1 reaches n2, n3, or each other through a cycle).
        if f0.contains(&n2)
            || f0.contains(&n3)
            || f1.contains(&n2)
            || f1.contains(&n3)
            || f0.contains(&n1)
            || f1.contains(&n0)
        {
            return Err("Cannot invert ring-locked stereocenter without breaking ring".into());
        }
        let (Some(p2), Some(p3)) = (
            self.atoms.get(n2).map(|a| a.xyz),
            self.atoms.get(n3).map(|a| a.xyz),
        ) else {
            return Err("Neighbor coordinates missing".into());
        };
        let normal_raw = cross3(sub3(p2, center_xyz), sub3(p3, center_xyz));
        let n_len = len3(normal_raw);
        if n_len < 1e-6 {
            return Err("Reference substituents are collinear".into());
        }
        let n_hat = scale3(normal_raw, 1.0 / n_len);
        let mut to_reflect: Vec<usize> = Vec::new();
        for &idx in f0.iter().chain(f1.iter()) {
            if idx != center_idx && idx != n2 && idx != n3 && !to_reflect.contains(&idx) {
                if self.atoms.get(idx).is_some_and(|a| a.frozen) {
                    return Err(
                        "Cannot invert stereocenter: substituent contains frozen atom".into(),
                    );
                }
                to_reflect.push(idx);
            }
        }
        for idx in to_reflect {
            if let Some(atom) = self.atoms.get_mut(idx) {
                let rel = sub3(atom.xyz, center_xyz);
                let proj = dot3(rel, n_hat);
                atom.xyz = add3(center_xyz, sub3(rel, scale3(n_hat, 2.0 * proj)));
            }
        }
        Ok(())
    }

    /// Compute orthonormal principal-inertia axes `(e0, e1, e2)` centered at `com`.
    fn principal_axes(&self, com: [f64; 3]) -> [[f64; 3]; 3] {
        // Mass-weighted covariance matrix S_ij = sum m_k r_ki r_kj (same eigenvectors as inertia tensor).
        let (mut s00, mut s11, mut s22, mut s01, mut s02, mut s12) =
            (0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64);
        for a in &self.atoms {
            let m = f64::from(element_info(&a.element).0).max(1.0);
            let [rx, ry, rz] = sub3(a.xyz, com);
            s00 += m * rx * rx;
            s11 += m * ry * ry;
            s22 += m * rz * rz;
            s01 += m * rx * ry;
            s02 += m * rx * rz;
            s12 += m * ry * rz;
        }
        let mut e0 = [1.0, 0.0, 0.0];
        let mut e1 = [0.0, 1.0, 0.0];
        let mut e2 = [0.0, 0.0, 1.0];

        let jacobi_step = |app: &mut f64,
                           aqq: &mut f64,
                           apq: &mut f64,
                           apr: &mut f64,
                           aqr: &mut f64,
                           vp: &mut [f64; 3],
                           vq: &mut [f64; 3]| {
            if apq.abs() < 1e-12 {
                return;
            }
            let tau = (*aqq - *app) / (2.0 * *apq);
            let t = if tau >= 0.0 {
                1.0 / (tau + (1.0 + tau * tau).sqrt())
            } else {
                -1.0 / (-tau + (1.0 + tau * tau).sqrt())
            };
            let c = 1.0 / (1.0 + t * t).sqrt();
            let sn = t * c;
            let old_apq = *apq;
            *app -= t * old_apq;
            *aqq += t * old_apq;
            *apq = 0.0;
            let (rp, rq) = (*apr, *aqr);
            *apr = c * rp - sn * rq;
            *aqr = sn * rp + c * rq;
            let (old_vp, old_vq) = (*vp, *vq);
            *vp = sub3(scale3(old_vp, c), scale3(old_vq, sn));
            *vq = add3(scale3(old_vp, sn), scale3(old_vq, c));
        };

        for _ in 0..12 {
            jacobi_step(
                &mut s00, &mut s11, &mut s01, &mut s02, &mut s12, &mut e0, &mut e1,
            );
            jacobi_step(
                &mut s00, &mut s22, &mut s02, &mut s01, &mut s12, &mut e0, &mut e2,
            );
            jacobi_step(
                &mut s11, &mut s22, &mut s12, &mut s01, &mut s02, &mut e1, &mut e2,
            );
        }

        // Sort eigenvectors by descending eigenvalue so planar molecules always put the normal on axis 2 (z').
        let mut cols = [(s00, e0), (s11, e1), (s22, e2)];
        cols.sort_by(|a, b| b.0.total_cmp(&a.0));
        let norm = |v: [f64; 3], fallback: [f64; 3]| -> [f64; 3] {
            let l = len3(v);
            if l > 1e-12 {
                scale3(v, 1.0 / l)
            } else {
                fallback
            }
        };
        let u0 = norm(cols[0].1, [1.0, 0.0, 0.0]);
        let u1 = norm(
            sub3(cols[1].1, scale3(u0, dot3(cols[1].1, u0))),
            [0.0, 1.0, 0.0],
        );
        let u2 = norm(cross3(u0, u1), [0.0, 0.0, 1.0]);
        [u0, u1, u2]
    }

    /// Detect approximate molecular point group (C1, Cs, Ci, C2, C2v, C2h, C3v, D2h, D3h, D6h, Td, Oh)
    /// around the center of mass in the principal-inertia frame within `tol` Å.
    pub(super) fn detect_point_group(&self, tol: f64) -> String {
        if self.atoms.len() <= 1 {
            return "Kh".into();
        }
        if self.cell.is_some() {
            return self.space_group.clone().unwrap_or_else(|| "P1".into());
        }
        let com = self.center_of_mass();
        let axes = self.principal_axes(com);
        let to_local = |p: [f64; 3]| -> [f64; 3] {
            let r = sub3(p, com);
            [dot3(r, axes[0]), dot3(r, axes[1]), dot3(r, axes[2])]
        };
        let rel: Vec<(&str, [f64; 3])> = self
            .atoms
            .iter()
            .map(|a| (a.element.as_str(), to_local(a.xyz)))
            .collect();

        let matches_op = |op: &dyn Fn([f64; 3]) -> [f64; 3]| -> bool {
            rel.iter().all(|&(el, p)| {
                let q = op(p);
                rel.iter()
                    .any(|&(el2, p2)| el2 == el && len3(sub3(p2, q)) <= tol)
            })
        };

        let has_inv = matches_op(&|p| [-p[0], -p[1], -p[2]]);
        let mirror_x = matches_op(&|p| [-p[0], p[1], p[2]]);
        let mirror_y = matches_op(&|p| [p[0], -p[1], p[2]]);
        let mirror_z = matches_op(&|p| [p[0], p[1], -p[2]]);
        let c2_x = matches_op(&|p| [p[0], -p[1], -p[2]]);
        let c2_y = matches_op(&|p| [-p[0], p[1], -p[2]]);
        let c2_z = matches_op(&|p| [-p[0], -p[1], p[2]]);
        let c3_z =
            matches_op(&|p| rotate_around_axis(p, [0.0, 0.0, 1.0], std::f64::consts::TAU / 3.0));
        let c4_z =
            matches_op(&|p| rotate_around_axis(p, [0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_2));
        let c6_z =
            matches_op(&|p| rotate_around_axis(p, [0.0, 0.0, 1.0], std::f64::consts::FRAC_PI_3));
        let c3_diag = matches_op(&|p| {
            let u = scale3([1.0, 1.0, 1.0], 1.0 / 3.0_f64.sqrt());
            rotate_around_axis(p, u, std::f64::consts::TAU / 3.0)
        });

        let c2_count = usize::from(c2_x) + usize::from(c2_y) + usize::from(c2_z);
        let mirror_count = usize::from(mirror_x) + usize::from(mirror_y) + usize::from(mirror_z);

        if c3_diag && c4_z && has_inv {
            "Oh".into()
        } else if c3_diag && c2_count == 3 {
            "Td".into()
        } else if c6_z && mirror_z && (c2_x || c2_y) {
            "D6h".into()
        } else if c3_z && mirror_z && (c2_x || c2_y) {
            "D3h".into()
        } else if c3_z && (mirror_x || mirror_y) {
            "C3v".into()
        } else if c2_count == 3 && mirror_count == 3 && has_inv {
            "D2h".into()
        } else if (c2_x && mirror_y && mirror_z)
            || (c2_y && mirror_x && mirror_z)
            || (c2_z && mirror_x && mirror_y)
        {
            "C2v".into()
        } else if has_inv && c2_count >= 1 && mirror_count >= 1 {
            "C2h".into()
        } else if c2_count >= 1 {
            "C2".into()
        } else if mirror_count >= 1 {
            "Cs".into()
        } else if has_inv {
            "Ci".into()
        } else {
            "C1".into()
        }
    }

    /// Snap noisy molecular coordinates onto the detected symmetry operations in the principal-inertia frame.
    pub(super) fn symmetrize(&mut self, tol: f64) -> String {
        if self.cell.is_some() || self.atoms.len() <= 1 {
            return self.detect_point_group(tol);
        }
        let com = self.center_of_mass();
        let axes = self.principal_axes(com);
        let to_local = |p: [f64; 3]| -> [f64; 3] {
            let r = sub3(p, com);
            [dot3(r, axes[0]), dot3(r, axes[1]), dot3(r, axes[2])]
        };
        let to_world = |q: [f64; 3]| -> [f64; 3] {
            add3(
                com,
                add3(
                    scale3(axes[0], q[0]),
                    add3(scale3(axes[1], q[1]), scale3(axes[2], q[2])),
                ),
            )
        };
        type SymOp = fn([f64; 3]) -> [f64; 3];
        let ops: [(&str, SymOp); 7] = [
            ("i", |p| [-p[0], -p[1], -p[2]]),
            ("sx", |p| [-p[0], p[1], p[2]]),
            ("sy", |p| [p[0], -p[1], p[2]]),
            ("sz", |p| [p[0], p[1], -p[2]]),
            ("c2x", |p| [p[0], -p[1], -p[2]]),
            ("c2y", |p| [-p[0], p[1], -p[2]]),
            ("c2z", |p| [-p[0], -p[1], p[2]]),
        ];
        for (_, op) in ops {
            let rel: Vec<(&str, [f64; 3])> = self
                .atoms
                .iter()
                .map(|a| (a.element.as_str(), to_local(a.xyz)))
                .collect();
            let mut pairs = Vec::with_capacity(rel.len());
            let mut valid = true;
            for &(el, p) in &rel {
                let q = op(p);
                let best = rel
                    .iter()
                    .enumerate()
                    .filter(|(_, (el2, _))| *el2 == el)
                    .min_by(|(_, (_, a)), (_, (_, b))| {
                        len3(sub3(*a, q)).total_cmp(&len3(sub3(*b, q)))
                    });
                if let Some((j, (_, pj))) = best
                    && len3(sub3(*pj, q)) <= tol
                {
                    pairs.push((j, q));
                } else {
                    valid = false;
                    break;
                }
            }
            if valid {
                let mut updated = vec![[0.0; 3]; self.atoms.len()];
                for (i, &(j, _)) in pairs.iter().enumerate() {
                    if let (Some((_, pi)), Some((_, pj))) = (rel.get(i), rel.get(j)) {
                        let avg = scale3(add3(*pi, op(*pj)), 0.5);
                        if let Some(slot) = updated.get_mut(i) {
                            *slot = to_world(avg);
                        }
                    }
                }
                for (atom, xyz) in self.atoms.iter_mut().zip(updated) {
                    if !atom.frozen {
                        atom.xyz = xyz;
                    }
                }
            }
        }
        let pg = self.detect_point_group(tol.min(0.05));
        self.space_group = Some(pg.clone());
        pg
    }

    /// Toggle an internal coordinate freeze (Bond / Angle / Dihedral) for Gaussian/ORCA export.
    pub(super) fn toggle_internal_freeze(&mut self, atoms: &[usize]) -> bool {
        if !(2..=4).contains(&atoms.len()) {
            return false;
        }
        if let Some(pos) = self
            .constraints
            .iter()
            .position(|c| c.atoms == atoms && c.scan.is_none())
        {
            self.constraints.remove(pos);
            false
        } else {
            self.constraints.retain(|c| c.atoms != atoms);
            self.constraints.push(InternalConstraint {
                atoms: atoms.to_vec(),
                scan: None,
            });
            true
        }
    }

    /// Register or update a 1D relaxed PES scan on the selected Bond / Angle / Dihedral.
    pub(super) fn set_internal_scan(
        &mut self,
        atoms: &[usize],
        steps: u16,
        step_size: f64,
    ) -> bool {
        if !(2..=4).contains(&atoms.len())
            || steps == 0
            || !step_size.is_finite()
            || step_size.abs() < 1e-6
        {
            return false;
        }
        self.constraints.retain(|c| c.atoms != atoms);
        self.constraints.push(InternalConstraint {
            atoms: atoms.to_vec(),
            scan: Some((steps.clamp(1, 200), step_size)),
        });
        true
    }

    /// Resolve the best unoccupied, clash-free `(surface_anchor, adsorbate_base, frame_axes)`
    /// for a given adsorbate species, height, and tilt on a periodic slab.
    /// Returns an error if every candidate site collides with existing atoms or adsorbates.
    #[allow(clippy::type_complexity)]
    pub(super) fn resolve_adsorbate_site(
        &self,
        site: AdsorbateSite,
        adsorbate: AdsorbateKind,
        height_ang: f64,
        tilt_deg: f64,
    ) -> Result<([f64; 3], [f64; 3], [[f64; 3]; 3]), String> {
        let Some(cell) = self.cell else {
            return Err("Enable a periodic slab before placing surface adsorbates.".into());
        };
        if self.atoms.is_empty() {
            return Err("Slab has no surface atoms.".into());
        }
        // Oriented surface frame: n_hat = normalize(a × b) oriented along +c (toward vacuum).
        let (va, vb, vc) = (cell.vectors[0], cell.vectors[1], cell.vectors[2]);
        let raw_n = cross3(va, vb);
        let n_len = len3(raw_n);
        if n_len < 1e-6 {
            return Err("Degenerate slab surface vectors a × b.".into());
        }
        let mut n_hat = scale3(raw_n, 1.0 / n_len);
        if dot3(n_hat, vc) < 0.0 {
            n_hat = scale3(n_hat, -1.0);
        }
        let a_len = len3(va);
        let t1 = if a_len > 1e-6 {
            let proj = sub3(va, scale3(n_hat, dot3(va, n_hat)));
            let pl = len3(proj);
            if pl > 1e-6 {
                scale3(proj, 1.0 / pl)
            } else {
                [1.0, 0.0, 0.0]
            }
        } else {
            [1.0, 0.0, 0.0]
        };
        let t2 = cross3(n_hat, t1);

        let h = height_ang.clamp(0.8, 5.0);
        // Find top heavy-atom surface layer along the oriented surface normal `n_hat`.
        let has_metal = self
            .atoms
            .iter()
            .any(|a| !matches!(a.element.as_str(), "H" | "C" | "N" | "O"));
        let max_h = self
            .atoms
            .iter()
            .filter(|a| !has_metal || !matches!(a.element.as_str(), "H" | "C" | "N" | "O"))
            .map(|a| dot3(a.xyz, n_hat))
            .fold(f64::NEG_INFINITY, f64::max);
        let top_atoms: Vec<[f64; 3]> = self
            .atoms
            .iter()
            .filter(|a| {
                (!has_metal || !matches!(a.element.as_str(), "H" | "C" | "N" | "O"))
                    && (max_h - dot3(a.xyz, n_hat)) <= 0.65
            })
            .map(|a| a.xyz)
            .collect();
        if top_atoms.is_empty() {
            return Err("Could not detect top surface layer.".into());
        }

        let (local_atoms, _) = adsorbate_template(adsorbate);
        let cell_mid = cell.center();
        let lateral_dist_to_mid = |pt: [f64; 3]| -> f64 {
            len3(sub3(
                sub3(pt, scale3(n_hat, dot3(pt, n_hat))),
                sub3(cell_mid, scale3(n_hat, dot3(cell_mid, n_hat))),
            ))
        };
        let site_clashes = |pt: [f64; 3]| -> bool {
            let base = add3(pt, scale3(n_hat, h));
            let proposed = propose_adsorbate_atoms(base, [t1, t2, n_hat], &local_atoms, tilt_deg);
            self.adsorbate_clash(&cell, n_hat, max_h, &proposed)
                .is_some()
        };

        let mut sorted_top = top_atoms.clone();
        sorted_top.sort_by(|a, b| lateral_dist_to_mid(*a).total_cmp(&lateral_dist_to_mid(*b)));

        let candidates: Vec<[f64; 3]> = match site {
            AdsorbateSite::Top => sorted_top,
            AdsorbateSite::Bridge => {
                let mut cands: Vec<[f64; 3]> = Vec::new();
                for &anchor in &sorted_top {
                    let mut min_d = f64::INFINITY;
                    let mut nbs: Vec<([f64; 3], f64)> = Vec::new();
                    for &p in &top_atoms {
                        for ix in -1..=1 {
                            for iy in -1..=1 {
                                let shift = cell.cartesian([f64::from(ix), f64::from(iy), 0.0]);
                                let cand = add3(p, shift);
                                let d = len3(sub3(cand, anchor));
                                if d > 0.5 && d < 5.0 {
                                    min_d = min_d.min(d);
                                    nbs.push((cand, d));
                                }
                            }
                        }
                    }
                    let cutoff = min_d * 1.15;
                    for (cand, d) in nbs {
                        if d <= cutoff {
                            let mid = scale3(add3(anchor, cand), 0.5);
                            if !cands
                                .iter()
                                .any(|&c| len3(cell.minimum_image(c, mid)) < 0.35)
                            {
                                cands.push(mid);
                            }
                        }
                    }
                }
                if cands.is_empty() {
                    return Err(
                        "Bridge site requires at least one neighboring surface atom within 5 Å."
                            .into(),
                    );
                }
                cands
            }
            AdsorbateSite::Hollow => {
                let mut cands: Vec<[f64; 3]> = Vec::new();
                for &anchor in &sorted_top {
                    let mut nbs: Vec<([f64; 3], f64)> = Vec::new();
                    for &p in &top_atoms {
                        for ix in -1..=1 {
                            for iy in -1..=1 {
                                let shift = cell.cartesian([f64::from(ix), f64::from(iy), 0.0]);
                                let cand = add3(p, shift);
                                let d = len3(sub3(cand, anchor));
                                if d > 0.5 && d < 5.0 {
                                    nbs.push((cand, d));
                                }
                            }
                        }
                    }
                    nbs.sort_by(|a, b| a.1.total_cmp(&b.1));
                    let max_edge = nbs.first().map_or(5.0, |&(_, d0)| d0 * 1.35);
                    for i in 0..nbs.len().min(8) {
                        let Some(&(p1, d1)) = nbs.get(i) else {
                            continue;
                        };
                        if d1 > max_edge {
                            break;
                        }
                        for j in (i + 1)..nbs.len().min(8) {
                            let Some(&(p2, d2)) = nbs.get(j) else {
                                continue;
                            };
                            if d2 > max_edge {
                                break;
                            }
                            let d12 = len3(sub3(p2, p1));
                            let area2 = len3(cross3(sub3(p1, anchor), sub3(p2, anchor)));
                            // Require a genuine non-collinear nearest-neighbor triangle.
                            if d12 <= max_edge && area2 > 0.35 * d1 * d2 {
                                let cen = scale3(add3(anchor, add3(p1, p2)), 1.0 / 3.0);
                                if !cands
                                    .iter()
                                    .any(|&c| len3(cell.minimum_image(c, cen)) < 0.35)
                                {
                                    cands.push(cen);
                                }
                            }
                        }
                    }
                }
                if cands.is_empty() {
                    return Err(
                        "Hollow site requires a non-collinear nearest-neighbor surface triangle."
                            .into(),
                    );
                }
                cands
            }
        };

        let mut ordered = candidates;
        ordered.sort_by(|a, b| lateral_dist_to_mid(*a).total_cmp(&lateral_dist_to_mid(*b)));
        let Some(site_surf) = ordered.into_iter().find(|&p| !site_clashes(p)) else {
            return Err(format!(
                "All {} sites are occupied or clash with existing atoms at {h:.2} Å — expand the supercell or raise height.",
                site.label().to_ascii_lowercase()
            ));
        };

        let base = add3(site_surf, scale3(n_hat, h));
        Ok((site_surf, base, [t1, t2, n_hat]))
    }

    /// Check proposed adsorbate atom coordinates against existing slab and adsorbate atoms.
    /// Surface chemisorption contacts allow down to `0.72 * (r_i + r_j)`, while lateral
    /// adsorbate-adsorbate contacts above the top metal plane require at least `max(2.15 Å, 0.85 * (r_i + r_j))`.
    fn adsorbate_clash(
        &self,
        cell: &Lattice,
        n_hat: [f64; 3],
        max_surface_h: f64,
        proposed: &[(&'static str, [f64; 3])],
    ) -> Option<(String, f64)> {
        for &(el, pos) in proposed {
            let ri = f64::from(element_info(el).1);
            for existing in &self.atoms {
                let rj = f64::from(element_info(&existing.element).1);
                let d = len3(cell.minimum_image(existing.xyz, pos));
                let is_upper_adsorbate = dot3(existing.xyz, n_hat) > max_surface_h + 0.45;
                let min_allowed = if is_upper_adsorbate {
                    (0.85 * (ri + rj)).max(2.15)
                } else {
                    0.72 * (ri + rj)
                };
                if d < min_allowed {
                    return Some((existing.element.clone(), d));
                }
            }
        }
        None
    }

    /// Place a catalysis adsorbate on the top layer of a periodic slab (`Top`, `Bridge`, `Hollow`).
    pub(super) fn place_adsorbate_on_slab(
        &mut self,
        site: AdsorbateSite,
        adsorbate: AdsorbateKind,
        height_ang: f64,
        tilt_deg: f64,
    ) -> Result<Vec<usize>, String> {
        let (_, base, axes) = self.resolve_adsorbate_site(site, adsorbate, height_ang, tilt_deg)?;
        let Some(cell) = self.cell else {
            return Err("Enable a periodic slab before placing surface adsorbates.".into());
        };
        let (local_atoms, local_bonds) = adsorbate_template(adsorbate);
        let proposed = propose_adsorbate_atoms(base, axes, &local_atoms, tilt_deg);

        let start_idx = self.atoms.len();
        let mut added = Vec::with_capacity(proposed.len());
        for (el, pos) in proposed {
            added.push(self.add_atom(el, pos, None));
        }
        // Assign explicit adsorbate internal bonds idempotently (never toggling triple -> single).
        for (a, b, order) in local_bonds {
            self.set_bond_order(start_idx + a, start_idx + b, order);
        }
        // Only infer surface-to-adsorbate bonds for newly added atoms so existing slab topology stays intact.
        for &new_i in &added {
            let Some(ai) = self.atoms.get(new_i).cloned() else {
                continue;
            };
            for old_j in 0..start_idx {
                let Some(aj) = self.atoms.get(old_j) else {
                    continue;
                };
                if should_skip_ionic_pair(&ai.element, &aj.element) {
                    continue;
                }
                let d = len3(cell.minimum_image(ai.xyz, aj.xyz));
                let cutoff = pair_bond_cutoff(&ai.element, &aj.element);
                if d > 0.4 && d <= cutoff {
                    self.set_bond_order(old_j, new_i, 1);
                }
            }
        }
        Ok(added)
    }

    /// Place an adsorbate directly at a specific enumerated surface site position & normal.
    pub(super) fn place_adsorbate_at_position(
        &mut self,
        base: [f64; 3],
        normal: [f64; 3],
        adsorbate: AdsorbateKind,
        tilt_deg: f64,
    ) -> Result<Vec<usize>, String> {
        let Some(cell) = self.cell else {
            return Err("Enable a periodic slab before placing surface adsorbates.".into());
        };
        if !base.iter().all(|v| v.is_finite())
            || !normal.iter().all(|v| v.is_finite())
            || !tilt_deg.is_finite()
        {
            return Err("Adsorbate site coordinates and tilt must be finite.".into());
        }
        let n_len = len3(normal);
        let n_hat = if n_len > 1e-8 {
            scale3(normal, 1.0 / n_len)
        } else {
            [0.0, 0.0, 1.0]
        };
        let mut t1 = sub3(cell.vectors[0], scale3(n_hat, dot3(cell.vectors[0], n_hat)));
        let t1_len = len3(t1);
        t1 = if t1_len > 1e-8 {
            scale3(t1, 1.0 / t1_len)
        } else {
            [1.0, 0.0, 0.0]
        };
        let t2 = cross3(n_hat, t1);
        let (local_atoms, local_bonds) = adsorbate_template(adsorbate);
        let proposed = propose_adsorbate_atoms(base, [t1, t2, n_hat], &local_atoms, tilt_deg);
        if proposed
            .iter()
            .any(|(_, p)| !p.iter().all(|v| v.is_finite()))
        {
            return Err("Proposed adsorbate has non-finite coordinates.".into());
        }
        let max_surface_h = self
            .atoms
            .iter()
            .filter(|a| !matches!(a.element.as_str(), "H" | "C" | "N" | "O"))
            .map(|a| dot3(a.xyz, n_hat))
            .fold(f64::NEG_INFINITY, f64::max);
        let ref_surface_h = if max_surface_h.is_finite() {
            max_surface_h
        } else {
            dot3(base, n_hat) - 1.8
        };
        if let Some((el, dist)) = self.adsorbate_clash(&cell, n_hat, ref_surface_h, &proposed) {
            return Err(format!(
                "Cannot place {} here: clashes with {el} at {dist:.2} Å — raise height or pick another site.",
                adsorbate.label()
            ));
        }

        let start_idx = self.atoms.len();
        let mut added = Vec::with_capacity(proposed.len());
        for (el, pos) in proposed {
            added.push(self.add_atom(el, pos, None));
        }
        for (a, b, order) in local_bonds {
            self.set_bond_order(start_idx + a, start_idx + b, order);
        }
        for &new_i in &added {
            let Some(ai) = self.atoms.get(new_i).cloned() else {
                continue;
            };
            for old_j in 0..start_idx {
                let Some(aj) = self.atoms.get(old_j) else {
                    continue;
                };
                if should_skip_ionic_pair(&ai.element, &aj.element) {
                    continue;
                }
                let d = len3(cell.minimum_image(ai.xyz, aj.xyz));
                let cutoff = pair_bond_cutoff(&ai.element, &aj.element);
                if d > 0.4 && d <= cutoff {
                    self.set_bond_order(old_j, new_i, 1);
                }
            }
        }
        Ok(added)
    }

    /// Enumerate surface Top / Bridge / Hollow adsorption sites on a periodic slab.
    pub(super) fn enumerated_adsorption_sites(
        &self,
        height_ang: f64,
    ) -> Vec<reshiki::materials3d::SurfaceSite> {
        let Some(cell) = self.cell else {
            return Vec::new();
        };
        if !self.is_slab() || self.atoms.len() > 260 {
            return Vec::new();
        }
        let elements: Vec<&str> = self.atoms.iter().map(|a| a.element.as_str()).collect();
        let positions: Vec<[f64; 3]> = self.atoms.iter().map(|a| a.xyz).collect();
        reshiki::materials3d::enumerate_adsorption_sites(
            &elements,
            &positions,
            cell.vectors,
            height_ang.clamp(0.8, 4.5),
        )
    }

    /// Detected crystal system (`Cubic`, `Hexagonal`, etc.) from lattice metric symmetry.
    pub(super) fn crystal_system(&self) -> Option<&'static str> {
        let cell = self.cell?;
        Some(reshiki::materials3d::detect_crystal_system(
            cell.vectors,
            0.05,
            0.5,
        ))
    }

    /// Apply Minkowski lattice reduction (`det(U) = +1`) and wrap atoms into the reduced cell.
    /// For slabs, reduces only the in-plane `(a, b)` basis so the vacuum vector `c` stays untouched.
    /// Preserves the existing bond graph and authored bond orders (e.g. C≡O).
    pub(super) fn reduce_cell_minkowski(&mut self) -> Result<&'static str, String> {
        let Some(cell) = self.cell else {
            return Err("Enable a periodic unit cell before reducing.".into());
        };
        let (reduced, _) = if self.is_slab() {
            reshiki::materials3d::reduce_slab_in_plane(cell.vectors)
        } else {
            reshiki::materials3d::reduce_cell_minkowski(cell.vectors)
        };
        self.wrap_into_cell(Lattice { vectors: reduced })?;
        Ok(reshiki::materials3d::detect_crystal_system(
            reduced, 0.05, 0.5,
        ))
    }

    fn prepare_interface_top(top_preset: Preset) -> Result<Structure, String> {
        let mut top = Structure::preset(top_preset);
        if top.cell.is_none() {
            return Err("Select a periodic crystal or slab as the top layer.".into());
        }
        if !top.is_slab() {
            top.cleave_miller_slab(0, 0, 1, 2, 10.0)?;
        }
        Ok(top)
    }

    /// Preview compatibility and best strain % for stacking `top_preset` onto this slab.
    pub(super) fn preview_interface_with(
        &self,
        top_preset: Preset,
    ) -> Option<reshiki::materials3d::InterfaceMatchPreview> {
        let bottom_cell = self.cell?;
        let top = Self::prepare_interface_top(top_preset).ok()?;
        let top_cell = top.cell?;
        reshiki::materials3d::preview_interface_match(
            bottom_cell.vectors,
            self.atoms.len(),
            top_cell.vectors,
            top.atoms.len(),
            3,
            8.0,
        )
    }

    /// Stack a strain-matched top slab onto this periodic slab to create a heterojunction interface.
    pub(super) fn build_interface_with(
        &self,
        top_preset: Preset,
        gap_ang: f64,
    ) -> Result<(Structure, f64, [u8; 2], [u8; 2]), String> {
        let Some(bottom_cell) = self.cell else {
            return Err("Interface stacking requires an active periodic slab.".into());
        };
        let top = Self::prepare_interface_top(top_preset)?;
        let Some(top_cell) = top.cell else {
            return Err("Top structure has no periodic cell.".into());
        };
        let bottom_atoms: Vec<(&str, [f64; 3])> = self
            .atoms
            .iter()
            .map(|a| (a.element.as_str(), a.xyz))
            .collect();
        let top_atoms: Vec<(&str, [f64; 3])> = top
            .atoms
            .iter()
            .map(|a| (a.element.as_str(), a.xyz))
            .collect();
        let iface = reshiki::materials3d::build_interface_slab(
            bottom_cell.vectors,
            &bottom_atoms,
            top_cell.vectors,
            &top_atoms,
            gap_ang.clamp(1.2, 6.0),
            12.0,
            3,
            8.0,
        )?;
        let mut atoms = Vec::with_capacity(iface.atoms.len());
        for a in iface.atoms {
            let source = if a.from_top {
                top.atoms.get(a.source_index)
            } else {
                self.atoms.get(a.source_index)
            };
            let mut a3 = source.cloned().unwrap_or_else(|| atom(&a.element, a.xyz));
            a3.xyz = a.xyz;
            // Preserve existing frozen flags on top; keep bottom substrate frozen unless already set.
            if !a.from_top {
                a3.frozen = true;
            }
            atoms.push(a3);
        }
        let mut out = Structure {
            name: format!("{} / {}", self.name, top.name),
            display_formula: None,
            space_group: Some("Interface".into()),
            atoms,
            bonds: Vec::new(),
            cell: Some(Lattice {
                vectors: iface.cell,
            }),
            notes: vec![format!(
                "Heterojunction interface ({}×{} bottom / {}×{} top · strain {:.2}% · bottom substrate frozen)",
                iface.bottom_repeat[0],
                iface.bottom_repeat[1],
                iface.top_repeat[0],
                iface.top_repeat[1],
                iface.strain_percent
            )],
            crossings: Vec::new(),
            constraints: Vec::new(),
        };
        out.detect_bonds();
        Ok((
            out,
            iface.strain_percent,
            iface.bottom_repeat,
            iface.top_repeat,
        ))
    }

    /// Substitutional doping: replace `count` maximally-spaced atoms of `from_el` with `to_el`.
    pub(super) fn substitute_doping(
        &mut self,
        from_el: &str,
        to_el: &str,
        count: usize,
    ) -> Result<usize, String> {
        let from_clean = clean_element(from_el);
        let to_clean = clean_element(to_el);
        if lookup_atomic_number(&to_clean).is_none() {
            return Err(format!("Unknown dopant element `{to_el}`"));
        }
        let candidates: Vec<usize> = self
            .atoms
            .iter()
            .enumerate()
            .filter_map(|(i, a)| (a.element == from_clean).then_some(i))
            .collect();
        if candidates.is_empty() {
            return Err(format!("No `{from_clean}` atoms in structure"));
        }
        let target = count.clamp(1, candidates.len());
        // Greedy farthest-point selection so dopants distribute evenly across the cell.
        let mut chosen = Vec::with_capacity(target);
        if let Some(&first) = candidates.first() {
            chosen.push(first);
        }
        while chosen.len() < target {
            let next = candidates
                .iter()
                .copied()
                .filter(|c| !chosen.contains(c))
                .max_by(|&a, &b| {
                    let min_d = |idx: usize| -> f64 {
                        let pa = self.atoms.get(idx).map_or([0.0; 3], |x| x.xyz);
                        chosen
                            .iter()
                            .map(|&ch| {
                                let pb = self.atoms.get(ch).map_or([0.0; 3], |x| x.xyz);
                                match self.cell {
                                    Some(cell) => len3(cell.minimum_image(pa, pb)),
                                    None => len3(sub3(pa, pb)),
                                }
                            })
                            .fold(f64::INFINITY, f64::min)
                    };
                    min_d(a).total_cmp(&min_d(b))
                });
            match next {
                Some(idx) => chosen.push(idx),
                None => break,
            }
        }
        self.substitute_atoms(&chosen, &to_clean);
        self.space_group = Some("P1 (doped)".into());
        Ok(chosen.len())
    }

    /// Create a point vacancy by removing 1 atom of `element` (preferring an atom near cell center).
    pub(super) fn create_vacancy(&mut self, element: &str) -> Result<usize, String> {
        let sym = clean_element(element);
        let center = self.center_of_mass();
        let target = self
            .atoms
            .iter()
            .enumerate()
            .filter(|(_, a)| a.element == sym)
            .min_by(|(_, a), (_, b)| {
                len3(sub3(a.xyz, center)).total_cmp(&len3(sub3(b.xyz, center)))
            })
            .map(|(i, _)| i);
        let Some(idx) = target else {
            return Err(format!("No `{sym}` atoms available for vacancy"));
        };
        self.delete_atoms(&[idx]);
        self.space_group = Some("P1 (vacancy)".into());
        Ok(idx)
    }

    /// Insert an interstitial atom at the largest interstitial void in the periodic unit cell.
    pub(super) fn insert_interstitial(&mut self, element: &str) -> Result<usize, String> {
        let sym = clean_element(element);
        if lookup_atomic_number(&sym).is_none() {
            return Err(format!("Unknown interstitial element `{element}`"));
        }
        let Some(cell) = self.cell else {
            return Err("Enable a periodic unit cell before inserting an interstitial.".into());
        };
        if self.atoms.len() >= MAX_STUDIO_ATOMS {
            return Err(format!("Structure reached {MAX_STUDIO_ATOMS}-atom limit."));
        }
        let grid = 8_usize;
        let mut best_pos = cell.center();
        let mut best_dist = -1.0_f64;
        for ix in 0..grid {
            for iy in 0..grid {
                for iz in 0..grid {
                    let frac = [
                        (ix as f64 + 0.5) / (grid as f64),
                        (iy as f64 + 0.5) / (grid as f64),
                        (iz as f64 + 0.5) / (grid as f64),
                    ];
                    let pos = cell.cartesian(frac);
                    let min_d = self
                        .atoms
                        .iter()
                        .map(|a| len3(cell.minimum_image(a.xyz, pos)))
                        .fold(f64::INFINITY, f64::min);
                    if min_d > best_dist {
                        best_dist = min_d;
                        best_pos = pos;
                    }
                }
            }
        }
        let idx = self.add_atom(&sym, best_pos, None);
        self.detect_bonds();
        self.space_group = Some("P1 (interstitial)".into());
        Ok(idx)
    }

    /// Pack `count` solvent molecules cleanly inside the periodic cell without steric clashes.
    pub(super) fn pack_solvent(
        &mut self,
        solvent: SolventKind,
        count: usize,
    ) -> Result<usize, String> {
        if self.cell.is_none() {
            self.enable_default_cell();
        }
        let Some(cell) = self.cell else {
            return Err("Could not create periodic box.".into());
        };
        type AtomSeed = (&'static str, [f64; 3]);
        type BondSeed = (usize, usize, u8);
        let template: (&[AtomSeed], &[BondSeed]) = match solvent {
            SolventKind::Water => (
                &[
                    ("O", [0.0, 0.0, 0.0]),
                    ("H", [0.76, 0.58, 0.0]),
                    ("H", [-0.76, 0.58, 0.0]),
                ],
                &[(0, 1, 1), (0, 2, 1)],
            ),
            SolventKind::Methanol => (
                &[
                    ("C", [-0.71, 0.0, 0.0]),
                    ("O", [0.71, 0.0, 0.0]),
                    ("H", [1.05, 0.89, 0.0]),
                    ("H", [-1.07, 1.03, 0.0]),
                    ("H", [-1.07, -0.51, 0.89]),
                    ("H", [-1.07, -0.51, -0.89]),
                ],
                &[(0, 1, 1), (1, 2, 1), (0, 3, 1), (0, 4, 1), (0, 5, 1)],
            ),
            SolventKind::Acetonitrile => (
                &[
                    ("C", [-1.46, 0.0, 0.0]),
                    ("C", [0.0, 0.0, 0.0]),
                    ("N", [1.16, 0.0, 0.0]),
                    ("H", [-1.83, 1.03, 0.0]),
                    ("H", [-1.83, -0.51, 0.89]),
                    ("H", [-1.83, -0.51, -0.89]),
                ],
                &[(0, 1, 1), (1, 2, 3), (0, 3, 1), (0, 4, 1), (0, 5, 1)],
            ),
            SolventKind::Co2 => (
                &[
                    ("C", [0.0, 0.0, 0.0]),
                    ("O", [1.16, 0.0, 0.0]),
                    ("O", [-1.16, 0.0, 0.0]),
                ],
                &[(0, 1, 2), (0, 2, 2)],
            ),
        };
        let n_per_mol = template.0.len();
        let target = count.clamp(1, 64);
        if self.atoms.len() + target * n_per_mol > MAX_STUDIO_ATOMS {
            return Err(format!(
                "Packing exceeds the {MAX_STUDIO_ATOMS}-atom limit."
            ));
        }
        // Deterministic Van der Corput / Halton low-discrepancy sequence for clean box filling.
        let halton = |mut i: usize, base: usize| -> f64 {
            let mut f = 1.0_f64;
            let mut r = 0.0_f64;
            while i > 0 {
                f /= base as f64;
                r += f * ((i % base) as f64);
                i /= base;
            }
            r
        };

        let mut placed = 0_usize;
        let max_trials = target * 40;
        for trial in 1..=max_trials {
            if placed >= target {
                break;
            }
            let frac = [halton(trial, 2), halton(trial, 3), halton(trial, 5)];
            let origin = cell.cartesian(frac);
            let yaw = halton(trial, 7) * std::f64::consts::TAU;
            let pitch = (halton(trial, 11) - 0.5) * std::f64::consts::PI;
            let candidate_pos: Vec<[f64; 3]> = template
                .0
                .iter()
                .map(|(_, loc)| {
                    let r1 = rotate_around_axis(*loc, [0.0, 0.0, 1.0], yaw);
                    let r2 = rotate_around_axis(r1, [0.0, 1.0, 0.0], pitch);
                    add3(origin, r2)
                })
                .collect();
            let clash = candidate_pos.iter().any(|&p| {
                self.atoms
                    .iter()
                    .any(|a| len3(cell.minimum_image(a.xyz, p)) < 2.05)
            });
            if !clash {
                let base_idx = self.atoms.len();
                for ((el, _), pos) in template.0.iter().zip(candidate_pos) {
                    self.add_atom(el, pos, None);
                }
                for &(a, b, order) in template.1 {
                    self.bonds
                        .push(Bond3::normalized(base_idx + a, base_idx + b, order));
                }
                placed += 1;
            }
        }
        if placed == 0 {
            return Err("No clash-free room left in unit cell (enlarge cell first).".into());
        }
        self.space_group = Some("P1".into());
        Ok(placed)
    }

    /// Compute the convex polygon where Miller plane `(h k l)` slices the unit cell box
    /// (for live translucent crystallographic plane preview in the 3D viewport).
    pub(super) fn miller_plane_polygon(&self, h: i32, k: i32, l: i32) -> Option<Vec<[f64; 3]>> {
        let cell = self.cell?;
        if h == 0 && k == 0 && l == 0 {
            return None;
        }
        // Plane in fractional coordinates: h*u + k*v + l*w = d, passing through the cell center (0.5, 0.5, 0.5).
        let (hf, kf, lf) = (f64::from(h), f64::from(k), f64::from(l));
        let d = 0.5 * (hf + kf + lf);
        let corners = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [1.0, 1.0, 1.0],
        ];
        let edges: [(usize, usize); 12] = [
            (0, 1),
            (0, 2),
            (1, 3),
            (2, 3),
            (4, 5),
            (4, 6),
            (5, 7),
            (6, 7),
            (0, 4),
            (1, 5),
            (2, 6),
            (3, 7),
        ];
        let eval = |p: [f64; 3]| hf * p[0] + kf * p[1] + lf * p[2] - d;
        let mut pts: Vec<[f64; 3]> = Vec::new();
        for (i, j) in edges {
            let (Some(&a), Some(&b)) = (corners.get(i), corners.get(j)) else {
                continue;
            };
            let va = eval(a);
            let vb = eval(b);
            let hit = if va.abs() < 1e-8 && vb.abs() < 1e-8 {
                continue;
            } else if va.abs() < 1e-8 {
                Some(a)
            } else if vb.abs() < 1e-8 {
                Some(b)
            } else if (va < 0.0 && vb > 0.0) || (va > 0.0 && vb < 0.0) {
                let t = va / (va - vb);
                Some([
                    a[0] + t * (b[0] - a[0]),
                    a[1] + t * (b[1] - a[1]),
                    a[2] + t * (b[2] - a[2]),
                ])
            } else {
                None
            };
            if let Some(frac) = hit {
                let cart = cell.cartesian(frac);
                if !pts.iter().any(|&p| len3(sub3(p, cart)) < 1e-4) {
                    pts.push(cart);
                }
            }
        }
        if pts.len() < 3 {
            return None;
        }
        let n = pts.len() as f64;
        let centroid = scale3(pts.iter().fold([0.0; 3], |acc, &p| add3(acc, p)), 1.0 / n);
        let recip = cell.reciprocal()?;
        let normal_raw = add3(
            scale3(recip[0], hf),
            add3(scale3(recip[1], kf), scale3(recip[2], lf)),
        );
        let normal = scale3(normal_raw, 1.0 / len3(normal_raw).max(1e-9));
        let ref_v = if normal[2].abs() < 0.85 {
            [0.0, 0.0, 1.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let u_raw = cross3(normal, ref_v);
        let u_ax = scale3(u_raw, 1.0 / len3(u_raw).max(1e-9));
        let v_ax = cross3(normal, u_ax);
        pts.sort_by(|&a, &b| {
            let ra = sub3(a, centroid);
            let rb = sub3(b, centroid);
            let aa = dot3(ra, v_ax).atan2(dot3(ra, u_ax));
            let ab = dot3(rb, v_ax).atan2(dot3(rb, u_ax));
            aa.total_cmp(&ab)
        });
        Some(pts)
    }

    /// Detect severe steric clashes (non-bonded pairs closer than 0.65 × covalent sum).
    pub(super) fn steric_clashes(&self) -> Vec<(usize, usize, f64)> {
        let n = self.atoms.len();
        if n > 400 {
            return Vec::new();
        }
        let bonded: HashSet<(usize, usize)> = self
            .bonds
            .iter()
            .map(|b| (b.a.min(b.b), b.a.max(b.b)))
            .collect();
        let mut clashes = Vec::new();
        for i in 0..n {
            let Some(ai) = self.atoms.get(i) else {
                continue;
            };
            let ri = f64::from(element_info(&ai.element).1);
            for j in (i + 1)..n {
                if bonded.contains(&(i, j)) {
                    continue;
                }
                let Some(aj) = self.atoms.get(j) else {
                    continue;
                };
                let rj = f64::from(element_info(&aj.element).1);
                let min_allowed = 0.65 * (ri + rj);
                let dist = match self.cell {
                    Some(cell) => len3(cell.minimum_image(ai.xyz, aj.xyz)),
                    None => len3(sub3(aj.xyz, ai.xyz)),
                };
                if dist < min_allowed {
                    clashes.push((i, j, dist));
                }
            }
        }
        clashes
    }

    /// Concise image-aware coordination summary for a selected atom
    /// (e.g. `CN = 6 · avg 3.145 Å (I×6)` for Pb in cubic CsPbI₃).
    pub(super) fn atom_coordination_summary(&self, idx: usize) -> Option<String> {
        let atom = self.atoms.get(idx)?;
        let mut dists = Vec::new();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        if let Some(cell) = self.cell {
            // Enumerate periodic images (j, shift) so multi-image contacts (like octahedral PbI6) count all 6.
            let mut seen: std::collections::BTreeSet<(usize, i8, i8, i8)> =
                std::collections::BTreeSet::new();
            for (j, nb) in self.atoms.iter().enumerate() {
                if should_skip_ionic_pair(&atom.element, &nb.element) {
                    continue;
                }
                let cutoff = pair_bond_cutoff(&atom.element, &nb.element);
                for ix in -1_i8..=1 {
                    for iy in -1_i8..=1 {
                        for iz in -1_i8..=1 {
                            if j == idx && (ix, iy, iz) == (0, 0, 0) {
                                continue;
                            }
                            let shift =
                                cell.cartesian([f64::from(ix), f64::from(iy), f64::from(iz)]);
                            let d = len3(sub3(add3(nb.xyz, shift), atom.xyz));
                            if d > 0.4 && d <= cutoff && seen.insert((j, ix, iy, iz)) {
                                dists.push(d);
                                *counts.entry(nb.element.as_str()).or_insert(0) += 1;
                            }
                        }
                    }
                }
            }
        } else {
            for b in &self.bonds {
                let other = if b.a == idx {
                    b.b
                } else if b.b == idx {
                    b.a
                } else {
                    continue;
                };
                if let Some(nb) = self.atoms.get(other) {
                    let d = len3(sub3(nb.xyz, atom.xyz));
                    dists.push(d);
                    *counts.entry(nb.element.as_str()).or_insert(0) += 1;
                }
            }
        }
        if dists.is_empty() {
            return Some("CN = 0 (unbonded)".into());
        }
        let avg = dists.iter().sum::<f64>() / (dists.len() as f64);
        let breakdown: Vec<String> = counts
            .into_iter()
            .map(|(el, n)| format!("{el}×{n}"))
            .collect();
        Some(format!(
            "CN = {} · avg {avg:.3} Å ({})",
            dists.len(),
            breakdown.join(", ")
        ))
    }

    /// Parse a multi-frame `.xyz` / `.extxyz` trajectory with strict `Properties=` column lookup
    /// (`species`, `pos`, `forces`/`force`) and frame-species consistency validation.
    pub(super) fn parse_multiframe_xyz(
        name: &str,
        text: &str,
    ) -> Result<Option<(Self, Vec<super::compute::TrajectoryFrame>)>, String> {
        let lines: Vec<&str> = text.lines().collect();
        let mut cursor = 0_usize;
        type ParsedAtom = (String, [f64; 3], Option<[f64; 3]>);
        type ParsedFrame = (Vec<ParsedAtom>, Option<Lattice>, Option<f64>);
        let mut parsed_frames: Vec<ParsedFrame> = Vec::new();
        let mut frame_no = 0_usize;

        while cursor < lines.len() {
            while cursor < lines.len() && lines.get(cursor).is_some_and(|l| l.trim().is_empty()) {
                cursor += 1;
            }
            if cursor >= lines.len() {
                break;
            }
            let Ok(n) = lines
                .get(cursor)
                .copied()
                .unwrap_or("")
                .trim()
                .parse::<usize>()
            else {
                return Ok(None);
            };
            if n == 0 || n > MAX_STUDIO_ATOMS || cursor + 2 + n > lines.len() {
                return if parsed_frames.is_empty() {
                    Ok(None)
                } else {
                    Err(format!(
                        "Trajectory frame {} has invalid atom count or truncated coordinates",
                        frame_no + 1
                    ))
                };
            }
            frame_no += 1;
            let comment = lines.get(cursor + 1).copied().unwrap_or("");
            let energy = extract_extxyz_scalar(comment, "energy");
            let cell = extract_extxyz_lattice(comment);
            let (species_col, pos_col, force_col) = parse_extxyz_properties(comment);
            let mut frame_atoms = Vec::with_capacity(n);
            for k in 0..n {
                let line = lines.get(cursor + 2 + k).copied().unwrap_or("");
                let toks: Vec<&str> = line.split_whitespace().collect();
                let (Some(&el), Some(xs), Some(ys), Some(zs)) = (
                    toks.get(species_col),
                    toks.get(pos_col),
                    toks.get(pos_col + 1),
                    toks.get(pos_col + 2),
                ) else {
                    return if parsed_frames.is_empty() {
                        Ok(None)
                    } else {
                        Err(format!(
                            "Trajectory frame {frame_no}, atom {}: missing columns",
                            k + 1
                        ))
                    };
                };
                let (Ok(x), Ok(y), Ok(z)) =
                    (xs.parse::<f64>(), ys.parse::<f64>(), zs.parse::<f64>())
                else {
                    return if parsed_frames.is_empty() {
                        Ok(None)
                    } else {
                        Err(format!(
                            "Trajectory frame {frame_no}, atom {}: invalid coordinates",
                            k + 1
                        ))
                    };
                };
                let force = force_col.and_then(|fc| {
                    let (fx, fy, fz) = (toks.get(fc)?, toks.get(fc + 1)?, toks.get(fc + 2)?);
                    Some([fx.parse().ok()?, fy.parse().ok()?, fz.parse().ok()?])
                });
                frame_atoms.push((clean_element(el), [x, y, z], force));
            }
            parsed_frames.push((frame_atoms, cell, energy));
            cursor += 2 + n;
        }
        if parsed_frames.len() < 2 {
            return Ok(None);
        }
        let Some(first) = parsed_frames.first() else {
            return Ok(None);
        };
        let n_atoms = first.0.len();
        let ref_species: Vec<&str> = first.0.iter().map(|a| a.0.as_str()).collect();
        for (idx, frame) in parsed_frames.iter().enumerate().skip(1) {
            if frame.0.len() != n_atoms {
                return Err(format!(
                    "Trajectory frame {} has {} atoms (expected {n_atoms})",
                    idx + 1,
                    frame.0.len()
                ));
            }
            for (atom_i, (el, _, _)) in frame.0.iter().enumerate() {
                if ref_species.get(atom_i).copied() != Some(el.as_str()) {
                    return Err(format!(
                        "Trajectory frame {} atom {} is {el} (expected {})",
                        idx + 1,
                        atom_i + 1,
                        ref_species.get(atom_i).copied().unwrap_or("?")
                    ));
                }
            }
        }
        let mut s = Self::empty();
        s.name = name.to_owned();
        s.cell = first.1;
        for (el, xyz, _) in &first.0 {
            s.add_atom(el, *xyz, None);
        }
        s.detect_bonds();
        let e0 = first.2.unwrap_or(0.0);
        let traj: Vec<super::compute::TrajectoryFrame> = parsed_frames
            .into_iter()
            .map(|(atoms, cell, energy_opt)| {
                let coords: Vec<[f64; 3]> = atoms.iter().map(|a| a.1).collect();
                let has_all_forces = atoms.iter().all(|a| a.2.is_some());
                let (forces, fmax_ev_a) = if has_all_forces {
                    let fs: Vec<[f64; 3]> = atoms.iter().filter_map(|a| a.2).collect();
                    let fm = fs.iter().map(|f| len3(*f)).fold(0.0_f64, f64::max);
                    (fs, Some(fm))
                } else {
                    (Vec::new(), None)
                };
                let energy = energy_opt.unwrap_or(e0);
                super::compute::TrajectoryFrame {
                    energy_ev: energy,
                    delta_e_ev: energy - e0,
                    fmax_ev_a,
                    fmax_comp_ev_a: None,
                    pressure_gpa: None,
                    stress_max_gpa: None,
                    temperature_k: None,
                    time_fs: None,
                    scan_value: None,
                    scan_unit: None,
                    point_converged: None,
                    coords,
                    cell,
                    forces,
                }
            })
            .collect();
        Ok(Some((s, traj)))
    }

    pub(super) fn to_qc_frame(&self, charge: i32, multiplicity: u32) -> Option<Frame> {
        if self.atoms.is_empty() {
            return None;
        }
        let numbers: Option<Vec<u8>> = self
            .atoms
            .iter()
            .map(|a| lookup_atomic_number(&a.element))
            .collect();
        let numbers = numbers?;
        let positions_angstrom: Vec<[f64; 3]> = self.atoms.iter().map(|a| a.xyz).collect();
        let drawing_atoms: Vec<Option<u64>> = self.atoms.iter().map(|a| a.source).collect();
        let frame = Frame {
            numbers,
            positions_angstrom,
            isotopes: if self.atoms.iter().any(|a| a.isotope.is_some()) {
                self.atoms.iter().map(|a| a.isotope.unwrap_or(0)).collect()
            } else {
                Vec::new()
            },
            masses_amu: Vec::new(),
            charge,
            multiplicity,
            drawing_atoms,
        };
        frame.validate().ok()?;
        Some(frame)
    }

    /// Use the same direct bonds and periodic images in the viewport and the drawing.
    /// An implicit hydrogen has no drawing ID and stays attached to its parent.
    pub(super) fn drawing_bonds(
        &self,
        cell: Option<Lattice>,
        xyz: impl Fn(usize, &Atom3) -> [f64; 3],
        id: impl Fn(usize) -> Option<u64>,
    ) -> (std::borrow::Cow<'_, [Bond3]>, Vec<Crossing>) {
        let Some(cell) = cell else {
            return (std::borrow::Cow::Borrowed(&self.bonds), Vec::new());
        };
        let oriented = |a, b, image: [i8; 3]| {
            if a <= b {
                Crossing { a, b, image }
            } else {
                Crossing {
                    a: b,
                    b: a,
                    image: image.map(|n| -n),
                }
            }
        };
        let mut direct = Vec::new();
        let mut crossing: Vec<_> = self
            .crossings
            .iter()
            .filter_map(|edge| Some(oriented(id(edge.a)?, id(edge.b)?, edge.image)))
            .collect();
        let mut seen: std::collections::HashSet<_> = crossing.iter().copied().collect();
        let mut add_images = |i: usize, j: usize, pa: [f64; 3], pb: [f64; 3], cutoff: f64| {
            let (Some(a), Some(b)) = (id(i), id(j)) else {
                return;
            };
            for x in -1_i8..=1 {
                for y in -1_i8..=1 {
                    for z in -1_i8..=1 {
                        let image = [x, y, z];
                        if image == [0; 3] || (i == j && image < [0; 3]) {
                            continue;
                        }
                        let shift = cell.cartesian(image.map(f64::from));
                        let d = len3(sub3(add3(pb, shift), pa));
                        if d > 0.4 && d <= cutoff {
                            let edge = oriented(a, b, image);
                            if seen.insert(edge) {
                                crossing.push(edge);
                            }
                        }
                    }
                }
            }
        };
        for bond in &self.bonds {
            let (Some(a), Some(b)) = (self.atoms.get(bond.a), self.atoms.get(bond.b)) else {
                continue;
            };
            let pa = xyz(bond.a, a);
            let pb = xyz(bond.b, b);
            let nearest = len3(cell.minimum_image(pa, pb));
            if len3(sub3(pb, pa)) <= nearest + 0.05 || id(bond.a).is_none() || id(bond.b).is_none()
            {
                direct.push(*bond);
            } else {
                add_images(
                    bond.a,
                    bond.b,
                    pa,
                    pb,
                    pair_bond_cutoff(&a.element, &b.element).max(nearest + 0.05),
                );
            }
        }
        // Only infer additional images for cells without stored connectivity.
        if self.crossings.is_empty() && self.atoms.len() <= 400 {
            for (i, a) in self.atoms.iter().enumerate() {
                for (j, b) in self.atoms.iter().enumerate().skip(i) {
                    if !should_skip_ionic_pair(&a.element, &b.element) {
                        add_images(
                            i,
                            j,
                            xyz(i, a),
                            xyz(j, b),
                            pair_bond_cutoff(&a.element, &b.element),
                        );
                    }
                }
            }
        }
        (std::borrow::Cow::Owned(direct), crossing)
    }

    pub(super) fn to_reshiki_document(&self, opts: RenderSceneOptions<'_>) -> Document {
        let mut doc = Document {
            canvas_theme: opts.canvas_theme,
            color_theme: opts.color_theme,
            ..Default::default()
        };
        // Keep Studio cell a/b/c labels at refined UI scale (~15 px when fitted) instead of 3x giant text.
        doc.drawing_style.font_size_pt = 5.2;
        let active_cell = opts.cell_override.or(self.cell);
        let xyz_of = |i: usize, atom: &Atom3| -> [f64; 3] {
            opts.coords_override
                .and_then(|ov| ov.get(i).copied())
                .unwrap_or(atom.xyz)
        };
        let center = if self.atoms.is_empty() {
            [0.0; 3]
        } else {
            let mut sum = [0.0; 3];
            for (i, a) in self.atoms.iter().enumerate() {
                sum = add3(sum, xyz_of(i, a));
            }
            scale3(sum, 1.0 / (self.atoms.len() as f64))
        };
        let scale_2d = 28.0_f32;
        let mut placed = Vec::with_capacity(self.atoms.len());
        for (i, atom) in self.atoms.iter().enumerate() {
            let xyz = xyz_of(i, atom);
            let p2d = World::new(
                ((xyz[0] - center[0]) as f32) * scale_2d,
                -((xyz[1] - center[1]) as f32) * scale_2d,
            );
            let id = doc.add_atom(&atom.element, p2d);
            if let Some(a) = doc.atom_mut(id) {
                a.charge = i32::from(atom.charge);
            }
            placed.push(Placed {
                id,
                xyz: xyz.map(|v| v as f32),
            });
        }
        let id = |i: usize| placed.get(i).map(|a| a.id);
        let (direct, crossing) = self.drawing_bonds(active_cell, xyz_of, id);
        for bond in direct.iter() {
            if let (Some(a), Some(b)) = (id(bond.a), id(bond.b)) {
                doc.add_bond(a, b, bond.order.clamp(1, 3), "plain");
            }
        }

        let mut model = Model3d::new(&doc, placed, Vec::new(), ForceField::Mmff94s);
        if let Some(lattice) = active_cell {
            // `with_cell` restores 1-based document atom IDs so `cell.crossing` and periodic
            // copy bonds resolve to the exact right atoms.
            model = model.with_cell(&doc, Some(lattice.to_cell(crossing)), Vec::new());
            model.repeat = opts.repeat.map(|r| r.clamp(1, 4));
            model.hide_cell_outline = !opts.show_cell;
        }
        model.display = Display::ThreeD;
        model.rotation = opts.rotation;
        model.style = opts.style;
        model.look = opts.look;
        // Space-filling spheres overlap center labels awkwardly; Studio draws clean
        // front-surface labels in SpaceFilling when explicitly requested.
        model.labels = if opts.style == models3d::Style::SpaceFilling {
            models3d::Labels::None
        } else {
            opts.labels
        };
        model.show_hydrogens = if opts.show_hydrogens {
            models3d::Hydrogens::All
        } else {
            models3d::Hydrogens::None
        };
        model.perspective = opts.perspective.clamp(0.0, 0.45);
        model.copy_opacity = opts.copy_opacity.clamp(0.0, 1.0);
        model.turning = opts.turning;
        model.size = 240.0;
        model.notes.push(format!("studio_name:{}", self.name));
        doc.models.push(model);
        models3d::require_version(&mut doc);
        doc
    }
}

/// Parse extXYZ `Properties=species:S:1:pos:R:3:forces:R:3` into `(species_col, pos_col, force_col)`.
/// Only declares a force column when explicitly named `forces` or `force` (never confuses `vel:R:3` with forces).
fn parse_extxyz_properties(comment: &str) -> (usize, usize, Option<usize>) {
    let mut species_col = 0_usize;
    let mut pos_col = 1_usize;
    let mut force_col: Option<usize> = None;
    let lower = comment.to_ascii_lowercase();
    let Some(idx) = lower.find("properties=") else {
        return (species_col, pos_col, None);
    };
    let rest = comment.get(idx + 11..).unwrap_or("");
    let val = if let Some(q) = rest.strip_prefix('"') {
        q.split_once('"').map_or(q, |(v, _)| v)
    } else {
        rest.split_whitespace().next().unwrap_or("")
    };
    let fields: Vec<&str> = val.split(':').collect();
    let mut col = 0_usize;
    for chunk in fields.chunks(3) {
        let [name, kind, count_s] = chunk else {
            break;
        };
        let Ok(count) = count_s.parse::<usize>() else {
            break;
        };
        let nl = name.to_ascii_lowercase();
        match (nl.as_str(), *kind) {
            ("species", "S") if count == 1 => species_col = col,
            ("pos", "R") if count == 3 => pos_col = col,
            ("forces" | "force", "R") if count == 3 => force_col = Some(col),
            _ => {}
        }
        col = col.saturating_add(count);
    }
    (species_col, pos_col, force_col)
}

fn extract_extxyz_scalar(comment: &str, key: &str) -> Option<f64> {
    let prefix = format!("{key}=");
    for tok in comment.split_whitespace() {
        if let Some(rest) = tok.strip_prefix(&prefix) {
            return rest
                .trim_matches('"')
                .parse::<f64>()
                .ok()
                .filter(|v| v.is_finite());
        }
    }
    None
}

fn extract_extxyz_lattice(comment: &str) -> Option<Lattice> {
    let idx = comment.find("Lattice=\"")?;
    let after = comment.get(idx + 9..)?;
    let end = after.find('"')?;
    let nums: Option<Vec<f64>> = after
        .get(..end)?
        .split_whitespace()
        .map(|s| s.parse::<f64>().ok())
        .collect();
    let v = nums?;
    let [a0, a1, a2, b0, b1, b2, c0, c1, c2] = v.as_slice() else {
        return None;
    };
    let lat = Lattice {
        vectors: [[*a0, *a1, *a2], [*b0, *b1, *b2], [*c0, *c1, *c2]],
    };
    (lat.volume() > 0.1).then_some(lat)
}

fn to_subscript(n: usize) -> String {
    n.to_string()
        .chars()
        .map(|c| match c {
            '0' => '₀',
            '1' => '₁',
            '2' => '₂',
            '3' => '₃',
            '4' => '₄',
            '5' => '₅',
            '6' => '₆',
            '7' => '₇',
            '8' => '₈',
            '9' => '₉',
            other => other,
        })
        .collect()
}

fn element_electronegativity(sym: &str) -> f32 {
    match sym {
        "Cs" => 0.79,
        "K" => 0.82,
        "Na" => 0.93,
        "Li" => 0.98,
        "Ca" => 1.00,
        "Mg" => 1.31,
        "Ti" => 1.54,
        "Be" => 1.57,
        "Al" => 1.61,
        "Zn" => 1.65,
        "Cr" => 1.66,
        "Fe" => 1.83,
        "Co" => 1.88,
        "Cu" => 1.90,
        "Si" => 1.90,
        "Ni" => 1.91,
        "Ag" => 1.93,
        "B" => 2.04,
        "P" => 2.19,
        "H" => 2.20,
        "Ru" => 2.20,
        "Pd" => 2.20,
        "Ir" => 2.20,
        "Pt" => 2.28,
        "Rh" => 2.28,
        "Pb" => 2.33,
        "Au" => 2.54,
        "C" => 2.55,
        "S" => 2.58,
        "I" => 2.66,
        "Br" => 2.96,
        "N" => 3.04,
        "Cl" => 3.16,
        "O" => 3.44,
        "F" => 3.98,
        _ => 2.00,
    }
}

fn should_skip_ionic_pair(e1: &str, e2: &str) -> bool {
    matches!(e1, "Cs" | "K") || matches!(e2, "Cs" | "K")
}

pub(super) fn pair_bond_cutoff(e1: &str, e2: &str) -> f64 {
    match (e1, e2) {
        ("Pb", "I") | ("I", "Pb") => 3.45,
        ("Na", "Cl") | ("Cl", "Na") => 3.05,
        ("Ti", "O") | ("O", "Ti") => 2.25,
        ("Pt", "Pt") => 2.92,
        ("Pt", "C") | ("C", "Pt") => 2.15,
        _ => {
            let r1 = f64::from(element_info(e1).1);
            let r2 = f64::from(element_info(e2).1);
            (r1 + r2) * 1.18 + 0.12
        }
    }
}

fn is_polyhedron_center(el: &str) -> bool {
    matches!(
        el,
        "Pb" | "Ti" | "Fe" | "Co" | "Ni" | "Cr" | "Mn" | "Ru" | "Rh" | "Ir" | "Al"
    )
}

fn is_polyhedron_ligand(el: &str) -> bool {
    matches!(el, "I" | "Br" | "Cl" | "F" | "O" | "S" | "N")
}

fn convex_hull_faces(pts: &[[f64; 3]], center: [f64; 3]) -> Vec<[[f64; 3]; 3]> {
    let n = pts.len();
    let mut faces = Vec::new();
    for i in 0..n {
        let Some(&p0) = pts.get(i) else { continue };
        for j in (i + 1)..n {
            let Some(&p1) = pts.get(j) else { continue };
            for k in (j + 1)..n {
                let Some(&p2) = pts.get(k) else { continue };
                let mut normal = cross3(sub3(p1, p0), sub3(p2, p0));
                let nl = len3(normal);
                if nl < 1e-6 {
                    continue;
                }
                normal = scale3(normal, 1.0 / nl);
                if dot3(normal, sub3(p0, center)) < 0.0 {
                    normal = scale3(normal, -1.0);
                }
                let all_behind = pts.iter().enumerate().all(|(m, &pm)| {
                    m == i || m == j || m == k || dot3(normal, sub3(pm, p0)) <= 1e-3
                });
                if all_behind {
                    faces.push([p0, p1, p2]);
                }
            }
        }
    }
    faces
}

fn rotate_around_axis(v: [f64; 3], axis_u: [f64; 3], angle_rad: f64) -> [f64; 3] {
    let c = angle_rad.cos();
    let s = angle_rad.sin();
    let term1 = scale3(v, c);
    let term2 = scale3(cross3(axis_u, v), s);
    let term3 = scale3(axis_u, dot3(axis_u, v) * (1.0 - c));
    add3(term1, add3(term2, term3))
}

fn open_directions(existing: &[[f64; 3]], count: usize) -> Vec<[f64; 3]> {
    let mut dirs = existing.to_vec();
    let candidates: [[f64; 3]; 14] = [
        [1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -1.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, 0.0, -1.0],
        [0.577, 0.577, 0.577],
        [-0.577, 0.577, 0.577],
        [0.577, -0.577, 0.577],
        [0.577, 0.577, -0.577],
        [-0.577, -0.577, 0.577],
        [-0.577, 0.577, -0.577],
        [0.577, -0.577, -0.577],
        [-0.577, -0.577, -0.577],
    ];
    let mut chosen = Vec::with_capacity(count);
    for _ in 0..count {
        let mut best = [0.0, 0.0, 1.0];
        let mut best_score = f64::NEG_INFINITY;
        for cand in candidates {
            let l = len3(cand);
            let unit = scale3(cand, 1.0 / l);
            let min_angle_score = if dirs.is_empty() {
                1.0
            } else {
                dirs.iter()
                    .map(|d| -dot3(unit, *d))
                    .fold(f64::INFINITY, f64::min)
            };
            if min_angle_score > best_score {
                best_score = min_angle_score;
                best = unit;
            }
        }
        dirs.push(best);
        chosen.push(best);
    }
    chosen
}

fn clean_element(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "*" {
        return "C".into();
    }
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return "C".into();
    };
    let mut out = String::new();
    out.extend(first.to_uppercase());
    for c in chars.take(1) {
        if c.is_ascii_alphabetic() {
            out.extend(c.to_lowercase());
        }
    }
    out
}

/// Exact atomic number lookup against ReShiki's full 118-element periodic table.
pub(super) fn lookup_atomic_number(symbol: &str) -> Option<u8> {
    let trimmed = symbol.trim();
    if trimmed.is_empty() {
        return None;
    }
    reshiki::chemistry::ELEMENTS
        .iter()
        .enumerate()
        .skip(1)
        .find_map(|(z, el)| (el.symbol == trimmed).then_some(z as u8))
}

/// Covalent and van der Waals radii (Å) for Z = 1..=118 (Alvarez 2008 / Mantina–Bondi).
fn element_radii(z: u8) -> (f32, f32) {
    const TABLE: [(f32, f32); 118] = [
        (0.31, 1.20), // 1 H
        (0.28, 1.40), // 2 He
        (1.28, 1.82), // 3 Li
        (0.96, 1.53), // 4 Be
        (0.84, 1.92), // 5 B
        (0.76, 1.70), // 6 C
        (0.71, 1.55), // 7 N
        (0.66, 1.52), // 8 O
        (0.57, 1.47), // 9 F
        (0.58, 1.54), // 10 Ne
        (1.66, 2.27), // 11 Na
        (1.41, 1.73), // 12 Mg
        (1.21, 1.84), // 13 Al
        (1.11, 2.10), // 14 Si
        (1.07, 1.80), // 15 P
        (1.05, 1.80), // 16 S
        (1.02, 1.75), // 17 Cl
        (1.06, 1.88), // 18 Ar
        (2.03, 2.75), // 19 K
        (1.76, 2.31), // 20 Ca
        (1.70, 2.11), // 21 Sc
        (1.60, 2.11), // 22 Ti
        (1.53, 2.07), // 23 V
        (1.39, 2.06), // 24 Cr
        (1.39, 2.05), // 25 Mn
        (1.32, 2.04), // 26 Fe
        (1.26, 2.00), // 27 Co
        (1.24, 1.97), // 28 Ni
        (1.32, 1.96), // 29 Cu
        (1.22, 2.01), // 30 Zn
        (1.22, 1.87), // 31 Ga
        (1.20, 2.11), // 32 Ge
        (1.19, 1.85), // 33 As
        (1.20, 1.90), // 34 Se
        (1.20, 1.85), // 35 Br
        (1.16, 2.02), // 36 Kr
        (2.20, 3.03), // 37 Rb
        (1.95, 2.49), // 38 Sr
        (1.90, 2.19), // 39 Y
        (1.75, 2.16), // 40 Zr
        (1.64, 2.07), // 41 Nb
        (1.54, 2.09), // 42 Mo
        (1.47, 2.09), // 43 Tc
        (1.46, 2.07), // 44 Ru
        (1.42, 2.05), // 45 Rh
        (1.39, 2.05), // 46 Pd
        (1.45, 2.11), // 47 Ag
        (1.44, 2.18), // 48 Cd
        (1.42, 1.93), // 49 In
        (1.39, 2.17), // 50 Sn
        (1.39, 2.06), // 51 Sb
        (1.38, 2.06), // 52 Te
        (1.39, 1.98), // 53 I
        (1.40, 2.16), // 54 Xe
        (2.44, 3.43), // 55 Cs
        (2.15, 2.68), // 56 Ba
        (2.07, 2.40), // 57 La
        (2.04, 2.35), // 58 Ce
        (2.03, 2.39), // 59 Pr
        (2.01, 2.29), // 60 Nd
        (1.99, 2.36), // 61 Pm
        (1.98, 2.29), // 62 Sm
        (1.98, 2.33), // 63 Eu
        (1.96, 2.37), // 64 Gd
        (1.94, 2.21), // 65 Tb
        (1.92, 2.29), // 66 Dy
        (1.92, 2.16), // 67 Ho
        (1.89, 2.35), // 68 Er
        (1.90, 2.27), // 69 Tm
        (1.87, 2.42), // 70 Yb
        (1.87, 2.21), // 71 Lu
        (1.75, 2.12), // 72 Hf
        (1.70, 2.17), // 73 Ta
        (1.62, 2.10), // 74 W
        (1.51, 2.17), // 75 Re
        (1.44, 2.16), // 76 Os
        (1.41, 2.13), // 77 Ir
        (1.36, 2.13), // 78 Pt
        (1.36, 2.14), // 79 Au
        (1.32, 2.23), // 80 Hg
        (1.45, 1.96), // 81 Tl
        (1.46, 2.02), // 82 Pb
        (1.48, 2.07), // 83 Bi
        (1.40, 1.97), // 84 Po
        (1.50, 2.02), // 85 At
        (1.50, 2.20), // 86 Rn
        (2.60, 3.48), // 87 Fr
        (2.21, 2.83), // 88 Ra
        (2.15, 2.47), // 89 Ac
        (2.06, 2.45), // 90 Th
        (2.00, 2.43), // 91 Pa
        (1.96, 2.41), // 92 U
        (1.90, 2.39), // 93 Np
        (1.87, 2.43), // 94 Pu
        (1.80, 2.44), // 95 Am
        (1.69, 2.45), // 96 Cm
        (1.68, 2.44), // 97 Bk
        (1.68, 2.45), // 98 Cf
        (1.65, 2.45), // 99 Es
        (1.67, 2.45), // 100 Fm
        (1.73, 2.46), // 101 Md
        (1.76, 2.46), // 102 No
        (1.61, 2.46), // 103 Lr
        (1.57, 2.30), // 104 Rf
        (1.49, 2.30), // 105 Db
        (1.43, 2.30), // 106 Sg
        (1.41, 2.30), // 107 Bh
        (1.34, 2.30), // 108 Hs
        (1.29, 2.30), // 109 Mt
        (1.28, 2.30), // 110 Ds
        (1.21, 2.30), // 111 Rg
        (1.22, 2.30), // 112 Cn
        (1.36, 2.30), // 113 Nh
        (1.43, 2.30), // 114 Fl
        (1.62, 2.30), // 115 Mc
        (1.75, 2.30), // 116 Lv
        (1.65, 2.30), // 117 Ts
        (1.57, 2.30), // 118 Og
    ];
    z.checked_sub(1)
        .and_then(|idx| TABLE.get(usize::from(idx)).copied())
        .unwrap_or((1.10, 1.80))
}

pub(super) fn element_info(symbol: &str) -> (u8, f32, f32) {
    if let Some(z) = lookup_atomic_number(symbol) {
        let (cov, vdw) = element_radii(z);
        (z, cov, vdw)
    } else {
        (0, 1.10, 1.80)
    }
}

pub(super) fn element_mass(symbol: &str) -> f64 {
    lookup_atomic_number(symbol)
        .and_then(|z| reshiki::chemistry::ELEMENTS.get(usize::from(z)))
        .map_or(12.011, reshiki::chemistry::Element::average_mass_amu)
}

pub(super) fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(super) fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn scale3(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub(super) fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(super) fn len3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}

fn atom(element: &str, xyz: [f64; 3]) -> Atom3 {
    Atom3 {
        element: element.into(),
        xyz,
        charge: 0,
        source: None,
        label: String::new(),
        frozen: false,
        magmom: 0.0,
        isotope: None,
    }
}

fn gcd_i64(mut a: i64, mut b: i64) -> i64 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn ext_gcd_i64(a: i64, b: i64) -> (i64, i64, i64) {
    if b == 0 {
        (a.abs(), if a < 0 { -1 } else { 1 }, 0)
    } else {
        let (g, x1, y1) = ext_gcd_i64(b, a % b);
        (g, y1, x1 - (a / b) * y1)
    }
}

type UnimodularBasis = ([i64; 3], [i64; 3], [i64; 3]);

/// Unimodular integer triple `(v1, v2, u3)` for coprime `(h, k, l)`:
/// `v1` and `v2` span `h*u + k*v + l*w = 0`, and `h*u3[0] + k*u3[1] + l*u3[2] = 1`.
fn miller_plane_unimodular_basis(h: i64, k: i64, l: i64) -> Result<UnimodularBasis, String> {
    let g_all = gcd_i64(gcd_i64(h, k), l);
    if g_all == 0 {
        return Err("Miller indices cannot all be zero.".into());
    }
    let (h, k, l) = (h / g_all, k / g_all, l / g_all);
    match (h != 0, k != 0, l != 0) {
        (false, false, false) => Err("Miller indices cannot all be zero.".into()),
        (true, false, false) => Ok(([0, 1, 0], [0, 0, 1], [h, 0, 0])),
        (false, true, false) => Ok(([1, 0, 0], [0, 0, 1], [0, k, 0])),
        (false, false, true) => Ok(([1, 0, 0], [0, 1, 0], [0, 0, l])),
        (true, true, false) => {
            let (g, x, y) = ext_gcd_i64(h, k);
            Ok(([-k / g, h / g, 0], [0, 0, 1], [x, y, 0]))
        }
        (true, false, true) => {
            let (g, x, z) = ext_gcd_i64(h, l);
            Ok(([-l / g, 0, h / g], [0, 1, 0], [x, 0, z]))
        }
        (false, true, true) => {
            let (g, y, z) = ext_gcd_i64(k, l);
            Ok(([1, 0, 0], [0, -l / g, k / g], [0, y, z]))
        }
        (true, true, true) => {
            let (g, x, y) = ext_gcd_i64(h, k);
            let (_, p, q) = ext_gcd_i64(g, l);
            let v1 = [-k / g, h / g, 0];
            let v2 = [-l * x, -l * y, g];
            let u3 = [x * p, y * p, q];
            Ok((v1, v2, u3))
        }
    }
}

/// 2D Gauss lattice reduction: finds the shortest, most orthogonal spanning pair in the plane.
fn gauss_reduce_2d(mut a: [f64; 3], mut b: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    for _ in 0..24 {
        if dot3(b, b) < dot3(a, a) {
            std::mem::swap(&mut a, &mut b);
        }
        let aa = dot3(a, a);
        if aa < 1e-12 {
            break;
        }
        let mu = (dot3(a, b) / aa).round();
        if mu.abs() < 0.5 {
            break;
        }
        b = sub3(b, scale3(a, mu));
    }
    (a, b)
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
        crossings: Vec::new(),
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
        crossings: Vec::new(),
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
        crossings: Vec::new(),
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
        crossings: Vec::new(),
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
        crossings: Vec::new(),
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
        crossings: Vec::new(),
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
        crossings: Vec::new(),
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
        crossings: Vec::new(),
        constraints: Vec::new(),
    }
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
        atoms.push(atom("C", [top_pt[0] + 0.04, top_pt[1], top_pt[2] + 1.91]));
        atoms.push(atom("O", [top_pt[0] + 0.07, top_pt[1], top_pt[2] + 3.10]));
    }
    let mut s = Structure {
        name: "Pt(111) + CO".into(),
        display_formula: Some("Pt₁₂(CO)".into()),
        space_group: Some("(111) slab".into()),
        atoms,
        bonds: Vec::new(),
        cell: Some(cell),
        notes: vec![
            "3-layer Pt(111) slab with ~11 Å vacuum, bottom layer frozen, and atop CO adsorbate."
                .into(),
        ],
        crossings: Vec::new(),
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

type AdsorbateAtomSeed = (&'static str, [f64; 3]);
type AdsorbateBondSeed = (usize, usize, u8);

fn adsorbate_template(
    adsorbate: AdsorbateKind,
) -> (Vec<AdsorbateAtomSeed>, Vec<AdsorbateBondSeed>) {
    match adsorbate {
        AdsorbateKind::Co => (
            vec![("C", [0.0, 0.0, 0.0]), ("O", [0.0, 0.0, 1.15])],
            vec![(0, 1, 3)],
        ),
        AdsorbateKind::H2o => (
            vec![
                ("O", [0.0, 0.0, 0.0]),
                ("H", [0.76, 0.0, 0.58]),
                ("H", [-0.76, 0.0, 0.58]),
            ],
            vec![(0, 1, 1), (0, 2, 1)],
        ),
        AdsorbateKind::Oh => (
            vec![("O", [0.0, 0.0, 0.0]), ("H", [0.0, 0.0, 0.97])],
            vec![(0, 1, 1)],
        ),
        AdsorbateKind::O => (vec![("O", [0.0, 0.0, 0.0])], vec![]),
        AdsorbateKind::H => (vec![("H", [0.0, 0.0, 0.0])], vec![]),
        AdsorbateKind::Ooh => (
            vec![
                ("O", [0.0, 0.0, 0.0]),
                ("O", [0.95, 0.0, 1.05]),
                ("H", [1.75, 0.0, 0.50]),
            ],
            vec![(0, 1, 1), (1, 2, 1)],
        ),
        AdsorbateKind::Nh3 => (
            vec![
                ("N", [0.0, 0.0, 0.0]),
                ("H", [0.94, 0.0, 0.38]),
                ("H", [-0.47, 0.81, 0.38]),
                ("H", [-0.47, -0.81, 0.38]),
            ],
            vec![(0, 1, 1), (0, 2, 1), (0, 3, 1)],
        ),
        AdsorbateKind::Ch3 => (
            vec![
                ("C", [0.0, 0.0, 0.0]),
                ("H", [1.03, 0.0, 0.36]),
                ("H", [-0.51, 0.89, 0.36]),
                ("H", [-0.51, -0.89, 0.36]),
            ],
            vec![(0, 1, 1), (0, 2, 1), (0, 3, 1)],
        ),
    }
}

fn propose_adsorbate_atoms(
    base: [f64; 3],
    [t1, t2, n_hat]: [[f64; 3]; 3],
    local_atoms: &[AdsorbateAtomSeed],
    tilt_deg: f64,
) -> Vec<AdsorbateAtomSeed> {
    let tilt_rad = tilt_deg.clamp(-75.0, 75.0).to_radians();
    let axis_z = add3(scale3(n_hat, tilt_rad.cos()), scale3(t1, tilt_rad.sin()));
    let axis_x = sub3(scale3(t1, tilt_rad.cos()), scale3(n_hat, tilt_rad.sin()));
    let axis_y = t2;
    local_atoms
        .iter()
        .map(|&(el, loc)| {
            let pos = add3(
                base,
                add3(
                    scale3(axis_x, loc[0]),
                    add3(scale3(axis_y, loc[1]), scale3(axis_z, loc[2])),
                ),
            );
            (el, pos)
        })
        .collect()
}

pub(super) fn is_metal_element(sym: &str) -> bool {
    let z = element_info(sym).0;
    // Alkali, alkaline earth, transition metals, post-transition metals, lanthanides, actinides
    matches!(
        z,
        3 | 4
            | 11..=13
            | 19..=31
            | 37..=50
            | 55..=84
            | 87..=116
    )
}

fn bfs_component(
    adj: &[Vec<usize>],
    start: usize,
    cut_edge: Option<(usize, usize)>,
) -> HashSet<usize> {
    let mut visited = HashSet::new();
    if start >= adj.len() {
        return visited;
    }
    let cut = cut_edge.map(|(a, b)| if a < b { (a, b) } else { (b, a) });
    let mut queue = VecDeque::new();
    visited.insert(start);
    queue.push_back(start);
    while let Some(u) = queue.pop_front() {
        let Some(neighbors) = adj.get(u) else {
            continue;
        };
        for &v in neighbors {
            let edge = if u < v { (u, v) } else { (v, u) };
            if cut == Some(edge) {
                continue;
            }
            if visited.insert(v) {
                queue.push_back(v);
            }
        }
    }
    visited
}

fn tarjan_bridges(adj: &[Vec<usize>], nodes: &HashSet<usize>) -> HashSet<(usize, usize)> {
    struct State<'a> {
        adj: &'a [Vec<usize>],
        nodes: &'a HashSet<usize>,
        timer: usize,
        disc: HashMap<usize, usize>,
        low: HashMap<usize, usize>,
        bridges: HashSet<(usize, usize)>,
    }

    fn dfs(u: usize, parent: Option<usize>, st: &mut State<'_>) {
        st.timer += 1;
        let t = st.timer;
        st.disc.insert(u, t);
        st.low.insert(u, t);
        let Some(neighbors) = st.adj.get(u) else {
            return;
        };
        for &v in neighbors {
            if !st.nodes.contains(&v) {
                continue;
            }
            if parent == Some(v) {
                continue;
            }
            if let Some(&dv) = st.disc.get(&v) {
                if let Some(lu) = st.low.get_mut(&u) {
                    *lu = (*lu).min(dv);
                }
            } else {
                dfs(v, Some(u), st);
                let lv = st.low.get(&v).copied().unwrap_or(usize::MAX);
                if let Some(lu) = st.low.get_mut(&u) {
                    *lu = (*lu).min(lv);
                }
                if lv > t {
                    let edge = if u < v { (u, v) } else { (v, u) };
                    st.bridges.insert(edge);
                }
            }
        }
    }

    let mut st = State {
        adj,
        nodes,
        timer: 0,
        disc: HashMap::with_capacity(nodes.len()),
        low: HashMap::with_capacity(nodes.len()),
        bridges: HashSet::new(),
    };
    let mut sorted: Vec<usize> = nodes.iter().copied().collect();
    sorted.sort_unstable();
    for u in sorted {
        if !st.disc.contains_key(&u) {
            dfs(u, None, &mut st);
        }
    }
    st.bridges
}
