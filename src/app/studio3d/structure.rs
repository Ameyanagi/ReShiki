//! Studio atoms, bonds, lattice math, coordination polyhedra and document conversion.
mod adsorption;
mod bonding;
mod cluster;
mod copied_group;
mod fragments;
mod geometry;
mod images;
mod materials;
pub(super) mod nanoparticle;
mod presets;
mod selection;
mod selection_transform;

pub(super) use cluster::SurfaceCluster;
pub(super) use copied_group::{CopiedGroup, CopiedGroupPlan};
pub(super) use fragments::{ElementPreview, FragmentAttachOption, FragmentPlan};
use reshiki::document::{Atom, Bond, Document, Point as World};
use reshiki::models3d::{self, Cell, Crossing, Display, ForceField, Model3d, Placed};
use reshiki::qcdata::Frame;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

/// Built structures must fit in a calculation frame.
pub(super) const MAX_STUDIO_ATOMS: usize = reshiki::qcdata::MAX_FRAME_ATOMS;

// The depths of a lifted drawing seed optimization. Even where they follow
// a drawing mark, they cannot assign a copied stereocentre's configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum GroupSource {
    Drawing,
    MarkedDrawing,
    Copied {
        from_drawing: bool,
        // Undo tracks the edit that supplied this site, even when a second
        // substitution reused the very same drawing ID. File links are local
        // to one session and never restored by a .rsk3d document.
        #[serde(skip)]
        edit: u64,
    },
}

fn drawing_source(doc: &Document) -> impl Fn(u64) -> GroupSource + use<> {
    let mut marked = doc
        .atoms
        .iter()
        .filter(|a| a.stereo.is_some() || a.stereo_group.is_some())
        .map(|a| a.id)
        .collect::<HashSet<_>>();
    // A wedge defines the atom at its narrow end. The other side of a
    // cut can still be copied if it contains no marked centers.
    for b in doc.bonds.iter().filter(|b| b.specifies_stereo()) {
        marked.insert(b.a);
        if b.order != 1 || b.display == "wavy" || b.stereo.is_some() || b.stereo_authoritative {
            marked.insert(b.b);
        }
    }
    move |id| {
        if marked.contains(&id) {
            GroupSource::MarkedDrawing
        } else {
            GroupSource::Drawing
        }
    }
}

/// QM/MM or ONIOM layer tag for multi-scale Gaussian (`ONIOM`) and ORCA (`QMMM`) jobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum OniomLayer {
    #[default]
    None,
    High,
    Medium,
    Low,
}

impl OniomLayer {
    pub(super) const ALL: [Self; 4] = [Self::None, Self::High, Self::Medium, Self::Low];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::None => "Off",
            Self::High => "High (QM)",
            Self::Medium => "Med",
            Self::Low => "Low (MM)",
        }
    }

    pub(super) fn gaussian_tag(self) -> &'static str {
        match self {
            Self::High => "H",
            Self::Medium => "M",
            Self::Low | Self::None => "L",
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Atom3 {
    pub element: String,
    pub xyz: [f64; 3],
    pub charge: i8,
    /// Original 2D drawing atom ID when opened from a ReShiki document.
    pub source: Option<u64>,
    /// An Undo snapshot can restore a drawn H after its old drawing ID was retired.
    #[serde(skip)]
    pub was_drawn_hydrogen: bool,
    /// Drawing ID of the P for which a flat lift inferred this H. Keep it
    /// through Undo, but never infer this provenance from a saved H site.
    #[serde(skip)]
    lifted_p_parent: Option<u64>,
    /// The loaded conformer's Step 0, independent of its current handedness.
    /// Undo restores this with the original atom, even after ID reassignment.
    #[serde(skip)]
    pub(super) drawing_input: Option<(bool, [f32; 3])>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_source: Option<GroupSource>,
    pub label: String,
    /// Placed from a surface template. A bridging oxygen can otherwise
    /// look identical to a lattice anion in a small periodic cell.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub adsorbate: bool,
    /// Frozen constraint flag (exported as VASP `F F F`, Gaussian `-1`, ORCA Constraints).
    pub frozen: bool,
    /// Initial atomic magnetic moment (μB) for spin-polarized DFT (VASP `MAGMOM`).
    #[serde(default)]
    pub magmom: f32,
    /// Optional explicit mass number (e.g. `2` for Deuterium, `13` for 13C).
    #[serde(default)]
    pub isotope: Option<u16>,
    /// Multi-scale ONIOM / QM-MM layer assignment (`High`, `Medium`, `Low`).
    #[serde(default)]
    pub layer: OniomLayer,
}

fn display_symbol(symbol: &str, isotope: Option<u16>) -> String {
    match (symbol, isotope) {
        ("H", Some(2)) => "D".into(),
        ("H", Some(3)) => "T".into(),
        (_, Some(mass)) => reshiki::chemistry::isotopes::nuclide_symbol(symbol, u32::from(mass)),
        (_, None) => symbol.to_owned(),
    }
}

impl Atom3 {
    pub(super) fn copy_edit(&self) -> Option<u64> {
        match self.group_source {
            Some(GroupSource::Copied { edit, .. }) => Some(edit),
            _ => None,
        }
    }

    pub(super) fn drawing_seed(&self) -> bool {
        matches!(
            self.group_source,
            Some(
                GroupSource::Drawing
                    | GroupSource::MarkedDrawing
                    | GroupSource::Copied {
                        from_drawing: true,
                        ..
                    }
            )
        )
    }

    pub(super) fn resolvable_drawing_seed(&self) -> bool {
        matches!(
            self.group_source,
            Some(
                GroupSource::Drawing
                    | GroupSource::Copied {
                        from_drawing: true,
                        ..
                    }
            )
        )
    }

    pub(super) fn clear_resolved_drawing_seed(&mut self) {
        match &mut self.group_source {
            Some(GroupSource::Drawing) => self.group_source = None,
            Some(GroupSource::Copied { from_drawing, .. }) => *from_drawing = false,
            _ => {}
        }
    }

    /// Plain XYZ uses a mass prefix, unlike the superscripts in display labels.
    pub(super) fn xyz_species(&self) -> std::borrow::Cow<'_, str> {
        match self.isotope {
            Some(mass) => format!("{mass}{}", self.element).into(),
            None => self.element.as_str().into(),
        }
    }

    pub(super) fn display_symbol(&self) -> String {
        display_symbol(&self.element, self.isotope)
    }

    fn mass_amu(&self) -> f64 {
        element_mass(&self.element, self.isotope)
    }

    fn replace_element(&mut self, symbol: &str) {
        if self.element != symbol {
            self.element = symbol.to_owned();
            self.isotope = None;
            self.lifted_p_parent = None;
        }
    }
}

fn drawing_isotope(atom: &reshiki::document::Atom) -> Option<u16> {
    u16::try_from(atom.isotope).ok().filter(|&mass| mass != 0)
}

/// Drawn bonds take precedence over overlapping multi-center contacts.
fn bonds_from_drawing(doc: &Document, indices: &BTreeMap<u64, usize>) -> Vec<Bond3> {
    let mut bonds = Vec::new();
    let mut attachments = Vec::new();
    for bond in doc.bonds.iter().filter(|b| b.order != 0) {
        match (indices.get(&bond.a), indices.get(&bond.b)) {
            (Some(&a), Some(&b)) if a != b => bonds.push(Bond3::normalized(a, b, bond.order)),
            // An attachment always connects to a physical atom outside its members.
            (Some(_), None) | (None, Some(_)) => attachments.push(bond),
            _ => {}
        }
    }
    if attachments.is_empty() {
        return bonds;
    }
    let mut seen: HashSet<_> = bonds.iter().map(|b| (b.a.min(b.b), b.a.max(b.b))).collect();
    for bond in attachments {
        for (a, b) in reshiki::attachments::bond_pairs(doc, bond) {
            if let (Some(&a), Some(&b)) = (indices.get(&a), indices.get(&b))
                && a != b
                && seen.insert((a.min(b), a.max(b)))
            {
                bonds.push(Bond3::normalized(a, b, bond.order));
            }
        }
    }
    bonds
}

/// Internal coordinate freeze or 1D relaxed PES scan (Gaussian ModRedundant / ORCA Scan).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct InternalConstraint {
    /// 2 atoms = Bond (Å), 3 = Angle (°), 4 = Dihedral (°).
    pub atoms: Vec<usize>,
    /// `None` = freeze coordinate; `Some((n_steps, step_size))` = 1D relaxed scan.
    pub scan: Option<(u16, f64)>,
}

impl InternalConstraint {
    // Reversing the whole pick preserves the coordinate, including a signed dihedral.
    pub(super) fn matches_coordinate(&self, atoms: &[usize]) -> bool {
        self.atoms == atoms || self.atoms.iter().rev().eq(atoms)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Bond3 {
    pub a: usize,
    pub b: usize,
    pub order: u8,
}

impl Bond3 {
    pub(super) fn normalized(a: usize, b: usize, order: u8) -> Self {
        // The drawing stores a dative bond donor first, even when its index is higher.
        let (a, b) = if a < b || order == reshiki::bonds::DATIVE {
            (a, b)
        } else {
            (b, a)
        };
        Self { a, b, order }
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

    /// Unit normal to the a–b plane pointing toward positive c.
    pub(super) fn surface_normal(&self) -> Result<[f64; 3], String> {
        let [_, _, n] = self.reciprocal().ok_or("Degenerate slab surface vectors")?;
        Ok(scale3(n, 1. / len3(n)))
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

    /// Compare corresponding sites in this cell, excluding uniform strain.
    /// Prepare the image search once for the whole structure or frame.
    pub(super) fn site_displacements_from(
        self,
        initial: Self,
    ) -> impl Fn([f64; 3], [f64; 3]) -> Option<[f64; 3]> {
        let minimum_image = reshiki::materials3d::minimum_image_search(Some(self.vectors));
        move |now, old| {
            let reference = if self == initial {
                old
            } else {
                self.cartesian(initial.fractional(old)?)
            };
            Some(minimum_image(sub3(now, reference)))
        }
    }

    /// Exact Wigner–Seitz minimum-image displacement vector for arbitrary triclinic,
    /// hexagonal, or heavily skewed lattices (reduces the basis before searching).
    pub(super) fn minimum_image(&self, p: [f64; 3], q: [f64; 3]) -> [f64; 3] {
        reshiki::materials3d::minimum_image_delta(self.vectors, sub3(q, p))
    }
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
    SeeSaw,
    TrigonalBipyramidal,
    SquarePyramidal,
    Octahedral,
    PentagonalBipyramidal,
    SquareAntiprismatic,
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
            "S" | "Se" | "Te" => &[
                Self::Bent,
                Self::Tetrahedral,
                Self::SeeSaw,
                Self::Octahedral,
                Self::Bare,
            ],
            "P" | "As" | "Sb" => &[
                Self::TrigonalPyramidal,
                Self::Tetrahedral,
                Self::TrigonalBipyramidal,
                Self::Octahedral,
                Self::Bare,
            ],
            "B" | "Al" => &[Self::TrigonalPlanar, Self::Tetrahedral, Self::Bare],
            "Si" | "Ge" => &[Self::Tetrahedral, Self::Octahedral, Self::Bare],
            "Be" | "Mg" => &[
                Self::Linear,
                Self::Tetrahedral,
                Self::Octahedral,
                Self::Bare,
            ],
            "H" | "F" | "Cl" | "Br" | "I" => &[Self::Terminal, Self::Bare],
            "Xe" | "Kr" => &[
                Self::Bare,
                Self::Linear,
                Self::SquarePlanar,
                Self::Octahedral,
            ],
            _ => &[
                Self::Bare,
                Self::Linear,
                Self::TrigonalPlanar,
                Self::Tetrahedral,
                Self::SquarePlanar,
                Self::TrigonalBipyramidal,
                Self::SquarePyramidal,
                Self::Octahedral,
                Self::PentagonalBipyramidal,
                Self::SquareAntiprismatic,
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
            Self::SeeSaw => "Seesaw",
            Self::TrigonalBipyramidal => "TBP",
            Self::SquarePyramidal => "SqPyr",
            Self::Octahedral => "Oct",
            Self::PentagonalBipyramidal => "PBP",
            Self::SquareAntiprismatic => "SqAP",
        }
    }

    pub(super) fn full_label(self) -> &'static str {
        match self {
            Self::Bare => "Bare atom (no auto-H)",
            Self::Terminal => "Terminal (1 bond / =O)",
            Self::Linear => "Linear (CN 2, 180°)",
            Self::Bent => "Bent (sp³, 104.5°)",
            Self::TrigonalPlanar => "Trigonal planar (CN 3, 120°)",
            Self::TrigonalPyramidal => "Trigonal pyramidal (sp³, 107°)",
            Self::Tetrahedral => "Tetrahedral (CN 4, 109.5°)",
            Self::SquarePlanar => "Square planar (CN 4, 90°)",
            Self::SeeSaw => "Seesaw (CN 4, disphenoidal)",
            Self::TrigonalBipyramidal => "Trigonal bipyramidal (CN 5)",
            Self::SquarePyramidal => "Square pyramidal (CN 5)",
            Self::Octahedral => "Octahedral (CN 6, 90°)",
            Self::PentagonalBipyramidal => "Pentagonal bipyramidal (CN 7)",
            Self::SquareAntiprismatic => "Square antiprismatic (CN 8)",
        }
    }

    pub(super) fn coordination(self) -> usize {
        match self {
            Self::Bare => 0,
            Self::Terminal => 1,
            Self::Linear | Self::Bent => 2,
            Self::TrigonalPlanar | Self::TrigonalPyramidal => 3,
            Self::Tetrahedral | Self::SquarePlanar | Self::SeeSaw => 4,
            Self::TrigonalBipyramidal | Self::SquarePyramidal => 5,
            Self::Octahedral => 6,
            Self::PentagonalBipyramidal => 7,
            Self::SquareAntiprismatic => 8,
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
            Self::SeeSaw => {
                // Two axial ligands along ±X (180°), two equatorial at 120° in the YZ plane.
                let mut out = Vec::with_capacity(4);
                if !attached {
                    out.push([-1.0, 0.0, 0.0]);
                }
                out.push([1.0, 0.0, 0.0]);
                out.push([0.0, 0.5, 3.0_f64.sqrt() * 0.5]);
                out.push([0.0, 0.5, -3.0_f64.sqrt() * 0.5]);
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
            Self::SquarePyramidal => {
                // Apical site along -X; four basal ligands at 100° from apical around the X axis.
                let angle = (100.0_f64).to_radians();
                let x = -angle.cos();
                let r = angle.sin();
                let mut out = Vec::with_capacity(5);
                if !attached {
                    out.push([-1.0, 0.0, 0.0]);
                }
                out.push(norm([x, r, 0.0]));
                out.push(norm([x, -r, 0.0]));
                out.push(norm([x, 0.0, r]));
                out.push(norm([x, 0.0, -r]));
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
            Self::PentagonalBipyramidal => {
                // Two axial ligands along ±X plus five equatorial ligands at 72° in the YZ plane.
                let mut out = Vec::with_capacity(7);
                if !attached {
                    out.push([-1.0, 0.0, 0.0]);
                }
                out.push([1.0, 0.0, 0.0]);
                for k in 0..5 {
                    let phi = f64::from(k) * std::f64::consts::TAU / 5.0;
                    out.push(norm([0.0, phi.cos(), phi.sin()]));
                }
                out
            }
            Self::SquareAntiprismatic => {
                // Ideal D4d square antiprism (equal edge lengths: polar angle cos θ = 1/√(1 + 2√2) ≈ 0.5112).
                let c = (1.0_f64 / (1.0 + 2.0 * 2.0_f64.sqrt())).sqrt();
                let s = (1.0 - c * c).sqrt();
                let mut raw = Vec::with_capacity(8);
                for k in 0..4 {
                    let phi = f64::from(k) * std::f64::consts::FRAC_PI_2;
                    raw.push(norm([c, s * phi.cos(), s * phi.sin()]));
                }
                for k in 0..4 {
                    let phi =
                        f64::from(k) * std::f64::consts::FRAC_PI_2 + std::f64::consts::FRAC_PI_4;
                    raw.push(norm([-c, s * phi.cos(), s * phi.sin()]));
                }
                // Rotate so vertex 0 aligns with [-1, 0, 0] when attached (preserving exact D4d symmetry).
                if let Some(&v0) = raw.first() {
                    let ex = scale3(v0, -1.0);
                    let ref_v = if ex[2].abs() < 0.9 {
                        [0.0, 0.0, 1.0]
                    } else {
                        [0.0, 1.0, 0.0]
                    };
                    let ey = norm(cross3(ref_v, ex));
                    let ez = cross3(ex, ey);
                    raw.into_iter()
                        .skip(usize::from(attached))
                        .map(|v| norm([dot3(v, ex), dot3(v, ey), dot3(v, ez)]))
                        .collect()
                } else {
                    raw
                }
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
    pub show_bond_orders: bool,
    pub style: models3d::Style,
    pub look: models3d::Look,
    pub labels: models3d::Labels,
    pub perspective: f32,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    Ethyl,
    Isopropyl,
    TertButyl,
    Vinyl,
    Ethynyl,
    Acetyl,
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
    pub(super) fn requires_metal_at(self, site: Option<usize>) -> bool {
        match self {
            Self::Cp => site.is_none(),
            Self::Bipy => site.is_none() || matches!(site, Some(0 | 6)),
            _ => false,
        }
    }

    pub(super) fn placement_hint_at(self, site: Option<usize>) -> &'static str {
        if self.requires_metal_at(site) {
            "Click a metal to attach the ligand or empty space to place it separately."
        } else if self.replaces_methyl_at(site) {
            "Click H or a terminal CH₃ to replace it, or an open site to attach."
        } else {
            "Click a terminal H to replace it, an open site to attach, or empty space to place."
        }
    }

    pub(super) const GROUPS: [Self; 15] = [
        Self::Methyl,
        Self::Hydroxyl,
        Self::Amino,
        Self::Carboxyl,
        Self::Trifluoromethyl,
        Self::Nitro,
        Self::Aldehyde,
        Self::Cyano,
        Self::Methoxy,
        Self::Ethyl,
        Self::Isopropyl,
        Self::TertButyl,
        Self::Vinyl,
        Self::Ethynyl,
        Self::Acetyl,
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
            | Self::Methoxy
            | Self::Ethyl
            | Self::Isopropyl
            | Self::TertButyl
            | Self::Vinyl
            | Self::Ethynyl
            | Self::Acetyl => FragmentCategory::Groups,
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
            Self::Ethyl => "−Et",
            Self::Isopropyl => "−iPr",
            Self::TertButyl => "−tBu",
            Self::Vinyl => "−CH=CH₂",
            Self::Ethynyl => "−C≡CH",
            Self::Acetyl => "−Ac",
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
            Self::Ethyl => "Ethyl (−CH₂CH₃)",
            Self::Isopropyl => "Isopropyl (−CH(CH₃)₂)",
            Self::TertButyl => "tert-Butyl (−C(CH₃)₃)",
            Self::Vinyl => "Vinyl (−CH=CH₂)",
            Self::Ethynyl => "Ethynyl (−C≡CH)",
            Self::Acetyl => "Acetyl (−COCH₃)",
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
    pub(super) a: usize,
    pub(super) b: usize,
    pub(super) image: [i8; 3],
    #[serde(default = "single_order")]
    pub(super) order: u8,
}

fn single_order() -> u8 {
    1
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Structure {
    pub name: String,
    pub display_formula: Option<String>,
    pub space_group: Option<String>,
    pub atoms: Vec<Atom3>,
    pub bonds: Vec<Bond3>,
    /// None permits distance-based image detection. An empty saved list
    /// means all known bonds are direct, even after the last image wraps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) crossings: Option<Vec<ImageBond>>,
    /// A user-created slab can have less vacuum than the automatic detector requires.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) slab: bool,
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
    Polyethylene,
    IsotacticPp,
    Pet,
}

impl Preset {
    pub(super) const ALL: [Self; 12] = [
        Self::Benzene,
        Self::Caffeine,
        Self::Ferrocene,
        Self::Ethanol,
        Self::NaCl,
        Self::Silicon,
        Self::TiO2Rutile,
        Self::CsPbI3Perovskite,
        Self::Pt111Slab,
        Self::Polyethylene,
        Self::IsotacticPp,
        Self::Pet,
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
            Self::Polyethylene => "PE · Polyethylene",
            Self::IsotacticPp => "PP · Isotactic",
            Self::Pet => "PET · Polyester",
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
                | Self::Polyethylene
                | Self::IsotacticPp
                | Self::Pet
        )
    }

    pub(super) fn preview_repeat(self) -> [u8; 3] {
        // The polymer examples already contain several repeats.
        match self {
            Self::Polyethylene | Self::IsotacticPp | Self::Pet => [1; 3],
            _ if self.is_periodic() => [2, 2, 1],
            _ => [1; 3],
        }
    }
}

impl std::fmt::Display for Preset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

impl Structure {
    pub(super) fn same_atom_order(&self, other: &Self) -> bool {
        self.atoms.len() == other.atoms.len()
            && self
                .atoms
                .iter()
                .zip(&other.atoms)
                .all(|(a, b)| a.element == b.element)
    }

    /// An in-place substitution can change the element without changing the
    /// indexed sites. Replacing the whole document resets pins separately.
    pub(super) fn same_site_positions(&self, other: &Self) -> bool {
        self.atoms.len() == other.atoms.len()
            && self
                .atoms
                .iter()
                .zip(&other.atoms)
                .all(|(a, b)| a.xyz == b.xyz && a.source == b.source)
    }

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
            crossings: None,
            slab: false,
            constraints: Vec::new(),
        }
    }

    /// Canonicalize undirected bond endpoints, drop invalid/self-loop entries,
    /// and deduplicate repeated pairs.
    pub(super) fn normalize_bonds(&mut self) {
        let n = self.atoms.len();
        let mut seen = std::collections::HashSet::with_capacity(self.bonds.len());
        let mut normalized = Vec::with_capacity(self.bonds.len());
        for bond in &self.bonds {
            if bond.a == bond.b || bond.a >= n || bond.b >= n || !(1..=7).contains(&bond.order) {
                continue;
            }
            let canon = Bond3::normalized(bond.a, bond.b, bond.order);
            if seen.insert((canon.a.min(canon.b), canon.a.max(canon.b))) {
                normalized.push(canon);
            }
        }
        self.bonds = normalized;
        let mut images = std::collections::HashSet::new();
        if self.cell.is_none() {
            self.crossings = None;
        } else if let Some(crossings) = &mut self.crossings {
            crossings.retain(|edge| {
                (1..=7).contains(&edge.order) && edge.a < n
                    && edge.b < n
                    && edge.image != [0; 3]
                    // Keep unwrapped bonds in older files and recovery drafts for
                    // Wrap. Deduplication needs to be able to reverse the edge.
                    && !edge.image.contains(&i8::MIN)
                    && images.insert((edge.a, edge.b, edge.image).min((
                        edge.b,
                        edge.a,
                        edge.image.map(|v| -v),
                    )))
            });
        }
    }

    pub(super) fn retire_changed_symmetry(&mut self, original: &Self) {
        // A slab label records how it was cut. Keep that provenance and
        // any new description supplied by the edit itself.
        if self.cell.is_some()
            && !original.slab
            && self.space_group.is_some()
            && self.space_group == original.space_group
            && (self.cell != original.cell
                || self
                    .atoms
                    .iter()
                    .map(|a| (&a.element, a.isotope, a.xyz))
                    .ne(original
                        .atoms
                        .iter()
                        .map(|a| (&a.element, a.isotope, a.xyz))))
        {
            self.space_group = Some("P1 (modified)".into());
        }
    }

    const SLAB_NOTE: &str = "Studio slab with vacuum along the third lattice vector.";
    const SURFACE_TOLERANCE_ANG: f64 = 0.45;

    pub(super) fn record_slab(&self, model: &mut Model3d) {
        model.notes.retain(|n| n != Self::SLAB_NOTE);
        if self.slab && self.cell.is_some() {
            model.notes.push(Self::SLAB_NOTE.into());
        }
    }

    pub(super) fn is_slab(&self) -> bool {
        self.slab_gap_origin().is_some()
    }

    /// Fractional c coordinate of a cut above the slab and its adsorbates.
    /// Measure gaps perpendicular to a–b even when c is tilted.
    fn slab_gap_origin(&self) -> Option<f64> {
        let [_, _, normal] = self.cell?.reciprocal()?;
        let height = std::f64::consts::TAU / len3(normal);
        if !self.slab && height < 10.0 {
            return None;
        }
        let mut layers = Vec::with_capacity(self.atoms.len() + 1);
        let mut adsorbates = Vec::new();
        for atom in &self.atoms {
            let z = (dot3(atom.xyz, normal) / std::f64::consts::TAU).rem_euclid(1.);
            if atom.adsorbate {
                adsorbates.push(z);
            } else {
                layers.push(z);
            }
        }
        if layers.is_empty() {
            // Without a substrate there is no preferred side of the gap.
            layers = std::mem::take(&mut adsorbates);
        }
        layers.sort_unstable_by(f64::total_cmp);
        layers.push(layers.first()? + 1.0);
        let &[lo, hi] = layers
            .array_windows()
            .max_by(|[a, b], [c, d]| (b - a).total_cmp(&(d - c)))?;
        // A deliberately built slab can have less vacuum than an imported
        // one, but removing the gap must restore bulk cell behavior.
        let minimum = if self.slab { 3.0 } else { 5.5 };
        // Studio places marked adsorbates on the upper face. In the widest
        // substrate gap (lo, hi), keep them above lo even when the separation
        // from the surface exceeds the empty space before the next slab.
        let mut top = lo;
        for z in adsorbates {
            let z = if z < lo { z + 1. } else { z };
            if z < hi {
                top = top.max(z);
            }
        }
        ((hi - lo) * height >= minimum).then_some(((top + hi) * 0.5).rem_euclid(1.0))
    }

    /// Read a calculation frame without changing its index order.
    pub(super) fn from_document_model(doc: &Document, model_index: usize) -> Option<Self> {
        Self::read_model(doc, doc.models.get(model_index)?, &[])
    }

    pub(super) fn from_linked_model(doc: &Document, model: &Model3d) -> Option<Self> {
        Self::read_model(doc, model, &model.studio_atom_order)
    }

    fn read_model(doc: &Document, model: &Model3d, frame_to_studio: &[usize]) -> Option<Self> {
        let seed_source = std::cell::LazyCell::new(|| drawing_source(doc));
        let positions = model.frame_positions();
        let sources = model.frame_sources();
        if positions.is_empty() {
            return None;
        }

        let total_slots = model.atoms.len() + model.hydrogens.len();
        let by_id: HashMap<_, _> = doc.atoms.iter().map(|a| (a.id, a)).collect();
        let labels: HashMap<_, _> = model
            .sites
            .iter()
            .map(|s| (s.id, s.label.as_str()))
            .collect();
        let mut atoms = Vec::with_capacity(positions.len());
        let mut slot_to_site: Vec<Option<usize>> = vec![None; total_slots];
        // Read the same slots as the calculation, but rebuild all references
        // (including folded hydrogen parents) in the editor's atom order.
        let mut studio_to_frame = vec![0; frame_to_studio.len()];
        for (frame, &site) in frame_to_studio.iter().enumerate() {
            *studio_to_frame.get_mut(site)? = frame;
        }
        for site in 0..positions.len() {
            let frame_idx = studio_to_frame.get(site).copied().unwrap_or(site);
            let pos = positions.get(frame_idx)?;
            let slot_idx = model
                .frame_atom_order
                .get(frame_idx)
                .copied()
                .unwrap_or(frame_idx);
            if let Some(entry) = slot_to_site.get_mut(slot_idx) {
                *entry = Some(site);
            }
            let source = sources.get(frame_idx).copied().flatten();
            let doc_atom = source.and_then(|id| by_id.get(&id).copied());
            let placed = model.atoms.get(slot_idx);
            let element = model
                .generated
                .as_ref()
                .and_then(|g| g.elements.get(slot_idx))
                .or_else(|| doc_atom.map(|a| &a.element))
                .cloned()
                .unwrap_or_else(|| if placed.is_some() { "C" } else { "H" }.into());
            let charge = doc_atom.map(|a| a.charge.clamp(-8, 8) as i8).unwrap_or(0);
            let label = placed
                .and_then(|p| labels.get(&p.id))
                .copied()
                .unwrap_or_default()
                .to_owned();
            atoms.push(Atom3 {
                element,
                adsorbate: false,
                xyz: pos.map(f64::from),
                charge,
                source,
                was_drawn_hydrogen: false,
                lifted_p_parent: None,
                drawing_input: model
                    .drawing_seeds
                    .get(slot_idx)
                    .copied()
                    .zip(model.drawing_seed_positions.get(slot_idx).copied()),
                group_source: if model.drawing_seeds.get(slot_idx) == Some(&true) {
                    source.map(&*seed_source)
                } else {
                    None
                },
                label,
                frozen: false,
                magmom: 0.0,
                isotope: doc_atom.and_then(drawing_isotope),
                layer: OniomLayer::None,
            });
        }

        let source_to_site: BTreeMap<u64, usize> = atoms
            .iter()
            .enumerate()
            .filter_map(|(idx, atom)| atom.source.map(|id| (id, idx)))
            .collect();
        let mut bonds = bonds_from_drawing(doc, &source_to_site);
        let parent_slots = std::cell::LazyCell::new(|| {
            model
                .atoms
                .iter()
                .enumerate()
                .map(|(slot, p)| (p.id, slot))
                .collect::<HashMap<_, _>>()
        });
        for (h_offset, h) in model.hydrogens.iter().enumerate() {
            let h_slot = model.atoms.len() + h_offset;
            let parent_slot = parent_slots.get(&h.parent).copied();
            if let (Some(p_slot), Some(h_site)) =
                (parent_slot, slot_to_site.get(h_slot).copied().flatten())
                && let Some(p_site) = slot_to_site.get(p_slot).copied().flatten()
                && p_site != h_site
            {
                let (lo, hi) = if p_site < h_site {
                    (p_site, h_site)
                } else {
                    (h_site, p_site)
                };
                bonds.push(Bond3 {
                    a: lo,
                    b: hi,
                    order: 1,
                });
            }
        }

        let cell = model.cell.as_ref().map(Lattice::from_cell);
        let crossings = model.cell.as_ref().map(|cell| {
            cell.crossing
                .iter()
                .filter_map(|edge| {
                    Some(ImageBond {
                        a: *source_to_site.get(&edge.a)?,
                        b: *source_to_site.get(&edge.b)?,
                        image: edge.image,
                        order: edge.order,
                    })
                })
                .collect()
        });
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
            slab: cell.is_some() && model.notes.iter().any(|n| n == Self::SLAB_NOTE),
            constraints: Vec::new(),
        };
        // Decide while the applied frame still has its original neighbors.
        // Subsequent substitutions can remove one or change every index.
        if !model.drawing_seed_positions.is_empty() && s.cell.is_none() {
            let origins: Vec<_> = s
                .atoms
                .iter()
                .map(|atom| atom.drawing_input.map(|(_, p)| p.map(f64::from)))
                .collect();
            s.resolve_drawing_seeds(&origins);
        }
        if s.name.is_empty() {
            s.name = if s.cell.is_some() {
                format!("{} crystal", s.formula_unicode())
            } else {
                s.formula_unicode()
            };
        }
        // The drawing owns the bond graph, including an intentionally empty one.
        Some(s)
    }

    pub(super) fn from_document_2d(doc: &Document, atom_ids: &[u64]) -> Result<Self, String> {
        let atom_ids: HashSet<_> = atom_ids.iter().copied().collect();
        let selected: Vec<&reshiki::document::Atom> = doc
            .atoms
            .iter()
            .filter(|a| a.attachment.is_none() && atom_ids.contains(&a.id))
            .collect();
        if selected.is_empty() {
            return Err("Select an atom or bond in the drawing.".into());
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
        // Start aromatic sites in the drawing plane. Elsewhere alternate the
        // seed depth, then honor defined stereo before adding hydrogens.
        let aromatic: HashSet<_> = doc
            .bonds
            .iter()
            .filter(|b| b.order == 4)
            .flat_map(|b| [b.a, b.b])
            .collect();
        let seed_source = drawing_source(doc);
        let mut id_to_idx = BTreeMap::new();
        let mut atoms = Vec::with_capacity(selected.len());
        for (idx, atom) in selected.iter().enumerate() {
            id_to_idx.insert(atom.id, idx);
            let z = if aromatic.contains(&atom.id) {
                0.
            } else if idx % 2 == 0 {
                0.04
            } else {
                -0.04
            };
            atoms.push(Atom3 {
                element: clean_element(&atom.element),
                adsorbate: false,
                xyz: [
                    (f64::from(atom.position.x) - cx) * scale,
                    -(f64::from(atom.position.y) - cy) * scale,
                    z,
                ],
                charge: atom.charge.clamp(-8, 8) as i8,
                source: Some(atom.id),
                was_drawn_hydrogen: false,
                lifted_p_parent: None,
                drawing_input: None,
                group_source: Some(seed_source(atom.id)),
                label: String::new(),
                frozen: false,
                magmom: 0.0,
                isotope: drawing_isotope(atom),
                layer: OniomLayer::None,
            });
        }
        let bonds = bonds_from_drawing(doc, &id_to_idx);
        let mut s = Self {
            name: String::new(),
            display_formula: None,
            space_group: None,
            atoms,
            bonds,
            cell: None,
            notes: vec!["Lifted from 2D drawing — run Optimize to relax 3D geometry.".into()],
            crossings: None,
            slab: false,
            constraints: Vec::new(),
        };
        // Count folded H on the drawing graph, before haptic contacts become
        // individual bonds. Drawn hydrogens already occupy their own sites.
        let physical = Document {
            atoms: selected.into_iter().cloned().collect(),
            bonds: doc
                .bonds
                .iter()
                .filter(|b| {
                    b.order != 0 && id_to_idx.contains_key(&b.a) && id_to_idx.contains_key(&b.b)
                })
                .cloned()
                .collect(),
            ..Document::default()
        };
        let graph = reshiki::chemistry::document::drawing_graph(&physical)
            .map_err(|err| err.to_string())?;
        let graph = reshiki::chemistry::normalize::functional_groups(&graph)?;
        // The user sees drawing IDs in the 2D toolbar, even for a molecule
        // that starts partway through the sheet.
        let facts = graph
            .atom_facts_with_labels(|i| {
                physical.atoms.get(i).map_or_else(
                    || "Atom".into(),
                    |atom| format!("{} #{}", atom.element, atom.id),
                )
            })
            .map_err(|reason| {
                format!("{reason}\nCheck the bonds, hydrogens and charges in this molecule.")
            })?;
        if s.atoms
            .iter()
            .any(|atom| atom.group_source == Some(GroupSource::MarkedDrawing))
            && let Ok(drawing) = reshiki::chemistry::document::prepare(&physical)
        {
            s.seed_drawing_stereo(&drawing);
        }
        // Each new hydrogen only changes its parent's neighborhood. Keep
        // drawing bond order so the directions match repeated +H placement.
        let mut neighbors: Vec<Vec<_>> = (0..s.atoms.len()).map(|_| Vec::new()).collect();
        for bond in &s.bonds {
            for (from, to, second) in [(bond.a, bond.b, false), (bond.b, bond.a, true)] {
                let (Some(a), Some(b), Some(adjacent)) =
                    (s.atoms.get(from), s.atoms.get(to), neighbors.get_mut(from))
                else {
                    return Err("A bond is missing an endpoint.".into());
                };
                let delta = sub3(b.xyz, a.xyz);
                adjacent.push(images::BondedNeighbor::direct(
                    to, delta, bond.order, second,
                ));
            }
        }
        for (parent, fact) in facts.into_iter().enumerate() {
            let first_h = s.atoms.len();
            s.append_hydrogens(
                parent,
                usize::from(fact.hydrogens),
                neighbors.get_mut(parent),
            );
            // AtomFacts combines typed and inferred H. Only an inferred P–H
            // can become redundant when a metal contact changes to dative.
            // label_h is a display cache and includes inferred hydrogens.
            if fact.hydrogens == 1
                && let Some(p) = physical.atoms.get(parent)
                && p.element == "P"
                && p.charge == 0
                && !p.no_implicit
                && p.explicit_h == 0
                && s.bond_order_sum(parent) == 5
                && let Some(h) = s.atoms.get_mut(first_h)
            {
                h.lifted_p_parent = Some(p.id);
            }
        }
        s.name = s.formula_unicode();
        Ok(s)
    }

    pub(super) fn center_of_mass(&self) -> [f64; 3] {
        if let Some(cell) = &self.cell {
            return cell.center();
        }
        if self.atoms.is_empty() {
            return [0.0; 3];
        }
        let mut total = 0.;
        let mut sum = [0.; 3];
        for atom in &self.atoms {
            let mass = atom.mass_amu();
            sum = add3(sum, scale3(atom.xyz, mass));
            total += mass;
        }
        scale3(sum, total.recip())
    }

    /// Keep custom preset grouping unless it would hide isotope labels.
    pub(super) fn formula_unicode(&self) -> String {
        if let Some(custom) = &self.display_formula
            && self.atoms.iter().all(|atom| atom.isotope.is_none())
        {
            return custom.clone();
        }
        if self.atoms.is_empty() {
            return "Empty".into();
        }
        let mut counts = BTreeMap::new();
        for atom in &self.atoms {
            *counts
                .entry((atom.element.as_str(), atom.isotope))
                .or_insert(0usize) += 1;
        }
        let mut ordered: Vec<_> = counts.into_iter().collect();
        if self.cell.is_none() && self.atoms.iter().any(|atom| atom.element == "C") {
            // Hill order, retaining mass order within each element.
            ordered.sort_by_key(|&((symbol, _), _)| match symbol {
                "C" => 0,
                "H" => 1,
                _ => 2,
            });
        } else {
            ordered.sort_by(|&((a, _), _), &((b, _), _)| {
                element_electronegativity(a).total_cmp(&element_electronegativity(b))
            });
        }
        let mut out = String::new();
        for ((symbol, isotope), count) in ordered {
            out.push_str(&display_symbol(symbol, isotope));
            if count > 1 {
                out.push_str(&to_subscript(count));
            }
        }
        out
    }

    pub(super) fn total_charge(&self) -> i32 {
        self.atoms.iter().map(|a| i32::from(a.charge)).sum()
    }

    pub(super) fn electrons_at_charge(&self, charge: i32) -> i64 {
        let z_sum: i64 = self
            .atoms
            .iter()
            .map(|a| i64::from(element_info(&a.element).0))
            .sum();
        z_sum - i64::from(charge)
    }

    pub(super) fn recommended_multiplicity(&self) -> u32 {
        self.multiplicity_at_charge(self.total_charge())
    }

    pub(super) fn multiplicity_at_charge(&self, charge: i32) -> u32 {
        if self.electrons_at_charge(charge) % 2 == 0 {
            1
        } else {
            2
        }
    }

    pub(super) fn frozen_count(&self) -> usize {
        self.atoms.iter().filter(|a| a.frozen).count()
    }

    pub(super) fn molar_mass(&self) -> f64 {
        self.atoms.iter().map(Atom3::mass_amu).sum()
    }

    pub(super) fn density_g_cm3(&self) -> Option<f64> {
        let vol = self.cell.as_ref()?.volume();
        if vol <= 1e-6 {
            return None;
        }
        Some(self.molar_mass() * 1.660_539_066_6 / vol)
    }

    pub(super) fn detect_bonds(&mut self) {
        self.bonds = self.detected_bonds(0).0;
        self.crossings = None;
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

    /// Collapse multiple images of a neighbor to one site for graph traversal.
    pub(super) fn adjacency(&self) -> Vec<Vec<usize>> {
        let mut adj = vec![Vec::new(); self.atoms.len()];
        for (Bond3 { a, b, .. }, _) in self.bonded_images() {
            // Self-images have no second site to visit.
            if let Ok([left, right]) = adj.get_disjoint_mut([a, b])
                && !left.contains(&b)
            {
                left.push(b);
                right.push(a);
            }
        }
        adj
    }

    /// Remove metal contacts so separate ligands stay in separate components.
    fn nonmetal_adjacency(&self, mut graph: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
        let is_metal = |i: usize| {
            self.atoms
                .get(i)
                .is_some_and(|a| is_metal_element(&a.element))
        };
        for (i, neighbors) in graph.iter_mut().enumerate() {
            if is_metal(i) {
                neighbors.clear();
            } else {
                neighbors.retain(|&j| !is_metal(j));
            }
        }
        graph
    }

    /// Whether this structure contains at least one metal atom (organometallic / slab / crystal).
    // The conformer table, overlay and multi-XYZ use the same RMSD basis.
    pub(super) fn conformer_heavy_fit(&self) -> bool {
        self.atoms
            .iter()
            .filter(|a| a.element != "H")
            .nth(1)
            .is_some()
    }

    pub(super) fn has_metals(&self) -> bool {
        self.atoms.iter().any(|a| is_metal_element(&a.element))
    }

    pub(super) fn add_atom(
        &mut self,
        element: &str,
        xyz: [f64; 3],
        bond_to: Option<usize>,
    ) -> usize {
        self.store_periodic_bonds();
        self.display_formula = None;
        let idx = self.atoms.len();
        self.atoms.push(atom(&clean_element(element), xyz));
        if let Some(parent) = bond_to
            && parent < idx
        {
            if self.cell.is_some() {
                self.set_bond_order(parent, idx, 1);
            } else {
                // A new nonperiodic site cannot already have a bond.
                self.bonds.push(Bond3 {
                    a: parent,
                    b: idx,
                    order: 1,
                });
            }
        }
        idx
    }

    pub(super) fn cycle_bond_order(&mut self, a: usize, b: usize) -> u8 {
        self.edit_bond(a, b, |order| match order {
            1 | 2 => order + 1,
            _ => 1,
        })
        .1
    }

    pub(super) fn set_bond_order(&mut self, a: usize, b: usize, order: u8) -> bool {
        let (old, new) = self.edit_bond(a, b, |_| order.clamp(1, 3));
        old != new
    }

    #[cfg(test)]
    pub(super) fn toggle_or_set_bond(&mut self, a: usize, b: usize, order: u8) {
        self.edit_bond(a, b, |old| {
            if old == order {
                old % 3 + 1
            } else {
                order.clamp(1, 3)
            }
        });
    }

    pub(super) fn remove_bond(&mut self, a: usize, b: usize) -> bool {
        self.edit_bond(a, b, |_| 0).0 != 0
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
                Some(Bond3::normalized(a, b, bond.order))
            })
            .collect();
        if let Some(crossings) = &mut self.crossings {
            crossings.retain_mut(|edge| {
                let (Some(&Some(a)), Some(&Some(b))) = (remap.get(edge.a), remap.get(edge.b))
                else {
                    return false;
                };
                edge.a = a;
                edge.b = b;
                true
            });
        }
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
        let sym = clean_element(element);
        for &idx in indices {
            if let Some(atom) = self.atoms.get_mut(idx)
                && atom.element != sym
            {
                self.display_formula = None;
                atom.replace_element(&sym);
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
        self.store_periodic_bonds();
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
                    xyz: add3(atom.xyz, shift),
                    source: None,
                    lifted_p_parent: None,
                    drawing_input: None,
                    ..atom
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
        if let Some(crossings) = &mut self.crossings {
            let mut new_crossings = Vec::new();
            for edge in crossings.iter() {
                if let (Some(&a), Some(&b)) = (old_to_new.get(&edge.a), old_to_new.get(&edge.b)) {
                    // Keep the direction of the image vector even when selection reverses the indices.
                    new_crossings.push(ImageBond { a, b, ..*edge });
                }
            }
            crossings.extend(new_crossings);
        }
        created
    }

    /// Detect severe steric clashes (non-bonded pairs closer than 0.65 × covalent sum).
    pub(super) fn steric_clashes(&self) -> Vec<(usize, usize, f64)> {
        let n = self.atoms.len();
        if n > 400 {
            return Vec::new();
        }
        let bonded: HashSet<(usize, usize)> = self
            .bonded_images()
            .map(|(b, _)| (b.a.min(b.b), b.a.max(b.b)))
            .collect();
        let image = reshiki::materials3d::minimum_image_search(self.cell.map(|cell| cell.vectors));
        let sites: Vec<_> = self
            .atoms
            .iter()
            .map(|a| (a.xyz, f64::from(element_info(&a.element).1)))
            .collect();
        let mut clashes = Vec::new();
        for (i, &(a, ri)) in sites.iter().enumerate() {
            for (j, &(b, rj)) in sites.iter().enumerate().skip(i + 1) {
                if bonded.contains(&(i, j)) {
                    continue;
                }
                let min_allowed = 0.65 * (ri + rj);
                let dist = len3(image(sub3(b, a)));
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
        self.atoms.get(idx)?;
        let neighbors = self.bonded_neighbors(idx);
        if neighbors.is_empty() {
            return Some("CN = 0 (unbonded)".into());
        }
        let mut total = 0.;
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for nb in &neighbors {
            total += len3(nb.delta);
            *counts
                .entry(&self.atoms.get(nb.index)?.element)
                .or_insert(0) += 1;
        }
        let avg = total / neighbors.len() as f64;
        let breakdown: Vec<String> = counts
            .into_iter()
            .map(|(el, n)| format!("{el}×{n}"))
            .collect();
        Some(format!(
            "CN = {} · avg {avg:.3} Å ({})",
            neighbors.len(),
            breakdown.join(", ")
        ))
    }

    /// Build the initial structure and preview frames from validated XYZ data.
    pub(super) fn parse_multiframe_xyz(
        name: &str,
        text: &str,
    ) -> Result<Option<(Self, Vec<super::compute::TrajectoryFrame>)>, String> {
        let Some(path) = reshiki::crystal::read_xyz_trajectory(text).map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let Some(first) = path.frames.first() else {
            return Ok(None);
        };
        let mut s = Self::empty();
        s.name = name.to_owned();
        s.cell = first.lattice.map(|vectors| Lattice { vectors });
        for ((z, mass), &xyz) in path.nuclei.into_iter().zip(&first.positions) {
            let element = reshiki::chemistry::ELEMENTS
                .get(usize::from(z))
                .ok_or("Unknown XYZ element")?;
            let mut site = atom(element.symbol, xyz);
            site.isotope = (mass != 0).then_some(mass);
            s.atoms.push(site);
        }
        s.detect_bonds();
        let e0 = first.energy;
        let traj = path
            .frames
            .into_iter()
            .map(|frame| {
                let coords = frame.positions;
                let cell = frame.lattice.map(|vectors| Lattice { vectors });
                let forces = frame.forces;
                let fmax_ev_a = forces.iter().copied().map(len3).reduce(f64::max);
                super::compute::TrajectoryFrame {
                    energy_ev: frame.energy,
                    delta_e_ev: frame.energy.zip(e0).map(|(energy, start)| energy - start),
                    fmax_ev_a,
                    fmax_comp_ev_a: None,
                    pressure: None,
                    stress_max_gpa: None,
                    temperature_k: frame.temperature_k,
                    target_temperature_k: frame.target_temperature_k,
                    md_step: frame.step,
                    time_fs: frame.time_fs,
                    scan_value: None,
                    scan_unit: None,
                    point_converged: None,
                    pet_component_count: 0,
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
            // This scene starts empty and uses one drawing ID per Studio site.
            let id = i as u64 + 1;
            let mut site = Atom::new(id, &atom.element, p2d);
            site.charge = i32::from(atom.charge);
            doc.atoms.push(site);
            placed.push(Placed {
                id,
                xyz: xyz.map(|v| v as f32),
            });
        }
        let id = |i: usize| placed.get(i).map(|a| a.id);
        let (direct, crossing) = self.drawing_bonds(active_cell, xyz_of, id);
        // This temporary document has no prior chemistry to invalidate per
        // bond. The Studio graph already has one direct edge per atom pair.
        doc.bonds = direct
            .iter()
            .filter_map(|b| Some(Bond::plain(id(b.a)?, id(b.b)?, b.order, "plain")))
            .collect();

        let mut model = Model3d::unfitted(placed, Vec::new(), ForceField::Mmff94s);
        if let Some(lattice) = active_cell {
            model.cell = Some(lattice.to_cell(crossing));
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
        model.show_bond_orders = opts.show_bond_orders;
        model.perspective = opts.perspective.clamp(0.0, 0.45);
        model.copy_opacity = opts.copy_opacity.clamp(0.0, 1.0);
        model.size = 240.0;
        self.record_slab(&mut model);
        model.notes.push(format!("studio_name:{}", self.name));
        doc.models.push(model);
        models3d::require_version(&mut doc);
        doc
    }
}

pub(super) fn to_subscript(n: usize) -> String {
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

/// Elements used by Studio's molecular solvent and adsorbate templates.
fn is_template_element(element: &str) -> bool {
    matches!(element, "H" | "C" | "N" | "O")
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

pub(super) fn rotate_around_axis(v: [f64; 3], axis_u: [f64; 3], angle_rad: f64) -> [f64; 3] {
    let c = angle_rad.cos();
    let s = angle_rad.sin();
    let term1 = scale3(v, c);
    let term2 = scale3(cross3(axis_u, v), s);
    let term3 = scale3(axis_u, dot3(axis_u, v) * (1.0 - c));
    add3(term1, add3(term2, term3))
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

pub(super) fn element_mass(symbol: &str, isotope: Option<u16>) -> f64 {
    lookup_atomic_number(symbol).map_or(12.011, |z| {
        reshiki::science::atomic_mass_amu(z, isotope.unwrap_or(0))
    })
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

impl Structure {
    pub(super) fn has_oniom_layers(&self) -> bool {
        self.atoms.iter().any(|a| a.layer != OniomLayer::None)
    }

    pub(super) fn layer_counts(&self) -> (usize, usize, usize) {
        let mut h = 0;
        let mut m = 0;
        let mut l = 0;
        for a in &self.atoms {
            match a.layer {
                OniomLayer::High => h += 1,
                OniomLayer::Medium => m += 1,
                OniomLayer::Low | OniomLayer::None => l += 1,
            }
        }
        (h, m, l)
    }
}

pub(super) fn atom(element: &str, xyz: [f64; 3]) -> Atom3 {
    Atom3 {
        element: element.into(),
        adsorbate: false,
        xyz,
        charge: 0,
        source: None,
        was_drawn_hydrogen: false,
        lifted_p_parent: None,
        drawing_input: None,
        group_source: None,
        label: String::new(),
        frozen: false,
        magmom: 0.0,
        isotope: None,
        layer: OniomLayer::None,
    }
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

pub(super) fn bfs_component(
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
