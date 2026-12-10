//! 3D molecular and periodic structure state, lattice math, supercells, Miller
//! slabs, coordination polyhedra, fragment builder, internal-coordinate editing,
//! Unicode chemical formulas, presets, and round-trip conversion with ReShiki `Document`.
use reshiki::document::{Document, Point as World};
use reshiki::models3d::{self, Cell, Crossing, Display, ForceField, Model3d, Placed};
use reshiki::qcdata::Frame;
use std::collections::{BTreeMap, HashSet, VecDeque};

/// Maximum atoms allowed when baking a supercell or slab in the POC.
pub(super) const MAX_STUDIO_ATOMS: usize = 2_000;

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

    pub(super) fn corners(&self) -> [[f64; 3]; 8] {
        std::array::from_fn(|i| {
            self.cartesian([
                f64::from((i & 1) as u8),
                f64::from(((i >> 1) & 1) as u8),
                f64::from(((i >> 2) & 1) as u8),
            ])
        })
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

    /// Exact minimum-image displacement vector for arbitrary triclinic/hexagonal lattices
    /// (searches all 27 surrounding lattice shifts so 120° hexagonal cells never mis-wrap).
    pub(super) fn minimum_image(&self, p: [f64; 3], q: [f64; 3]) -> [f64; 3] {
        let d = sub3(q, p);
        let Some(mut df) = self.fractional(d) else {
            return d;
        };
        for comp in &mut df {
            *comp -= comp.round();
        }
        let mut best = self.cartesian(df);
        let mut best_d2 = dot3(best, best);
        for ix in -1_i8..=1 {
            for iy in -1_i8..=1 {
                for iz in -1_i8..=1 {
                    if ix == 0 && iy == 0 && iz == 0 {
                        continue;
                    }
                    let cand = self.cartesian([
                        df[0] + f64::from(ix),
                        df[1] + f64::from(iy),
                        df[2] + f64::from(iz),
                    ]);
                    let d2 = dot3(cand, cand);
                    if d2 < best_d2 {
                        best_d2 = d2;
                        best = cand;
                    }
                }
            }
        }
        best
    }
}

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
pub enum FragmentKind {
    Methyl,
    Hydroxyl,
    Amino,
    Carboxyl,
    Phenyl,
    Trifluoromethyl,
    Carbonyl,
    Water,
    Nitro,
}

impl FragmentKind {
    pub(super) const ALL: [Self; 9] = [
        Self::Methyl,
        Self::Hydroxyl,
        Self::Amino,
        Self::Carboxyl,
        Self::Phenyl,
        Self::Trifluoromethyl,
        Self::Carbonyl,
        Self::Water,
        Self::Nitro,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Methyl => "−CH₃",
            Self::Hydroxyl => "−OH",
            Self::Amino => "−NH₂",
            Self::Carboxyl => "−COOH",
            Self::Phenyl => "−Ph",
            Self::Trifluoromethyl => "−CF₃",
            Self::Carbonyl => "−CO",
            Self::Water => "−H₂O",
            Self::Nitro => "−NO₂",
        }
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Structure {
    pub name: String,
    pub display_formula: Option<String>,
    pub space_group: Option<String>,
    pub atoms: Vec<Atom3>,
    pub bonds: Vec<Bond3>,
    pub cell: Option<Lattice>,
    pub notes: Vec<String>,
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
        };
        if s.name.is_empty() {
            s.name = if s.cell.is_some() {
                format!("{} crystal", s.formula_unicode())
            } else {
                s.formula_unicode()
            };
        }
        if s.bonds.is_empty() && s.atoms.len() > 1 {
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
        if n > 400 {
            return self.bonds.len();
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

    pub(super) fn distance_between(&self, p: [f64; 3], q: [f64; 3]) -> f64 {
        let d = match &self.cell {
            Some(cell) => cell.minimum_image(p, q),
            None => sub3(q, p),
        };
        len3(d)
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
                if next == blocked || visited.contains(&next) {
                    continue;
                }
                visited.insert(next);
                queue.push_back(next);
            }
        }
        if visited.contains(&blocked) {
            return vec![start];
        }
        visited.into_iter().collect()
    }

    pub(super) fn set_bond_length(&mut self, a: usize, b: usize, target_angstrom: f64) -> bool {
        if a == b || !target_angstrom.is_finite() || !(0.4..=12.0).contains(&target_angstrom) {
            return false;
        }
        let (Some(pa), Some(pb)) = (
            self.atoms.get(a).map(|x| x.xyz),
            self.atoms.get(b).map(|x| x.xyz),
        ) else {
            return false;
        };
        let d = sub3(pb, pa);
        let cur = len3(d);
        if cur < 1e-6 {
            return false;
        }
        let delta = scale3(d, (target_angstrom - cur) / cur);
        let frag = self.connected_fragment(b, a);
        for idx in frag {
            if let Some(atom) = self.atoms.get_mut(idx) {
                atom.xyz = add3(atom.xyz, delta);
            }
        }
        true
    }

    pub(super) fn set_bond_angle_deg(
        &mut self,
        a: usize,
        b: usize,
        c: usize,
        target_deg: f64,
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
        let frag = self.connected_fragment(c, b);
        for idx in frag {
            if let Some(atom) = self.atoms.get_mut(idx) {
                let rel = sub3(atom.xyz, pb);
                atom.xyz = add3(pb, rotate_around_axis(rel, axis_u, delta_rad));
            }
        }
        true
    }

    pub(super) fn set_dihedral_deg(
        &mut self,
        a: usize,
        b: usize,
        c: usize,
        d: usize,
        target_deg: f64,
    ) -> bool {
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
        let frag = self.connected_fragment(d, c);
        for idx in frag {
            if let Some(atom) = self.atoms.get_mut(idx) {
                let rel = sub3(atom.xyz, pc);
                atom.xyz = add3(pc, rotate_around_axis(rel, axis_u, delta_rad));
            }
        }
        true
    }

    pub(super) fn attach_fragment(
        &mut self,
        anchor_idx: Option<usize>,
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
                let existing: Vec<[f64; 3]> = neighbors
                    .iter()
                    .filter_map(|&n| {
                        let d = sub3(self.atoms.get(n)?.xyz, anchor.xyz);
                        let l = len3(d);
                        (l > 1e-6).then(|| scale3(d, 1.0 / l))
                    })
                    .collect();
                let dir = open_directions(&existing, 1)
                    .into_iter()
                    .next()
                    .unwrap_or([1.0, 0.0, 0.0]);
                (Some(idx), anchor.xyz, dir)
            }
        } else {
            (None, [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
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
                    });
                }
            }
        }
        if slab_atoms.is_empty() {
            return Err("No atoms landed inside that slab slice — try increasing layers.".into());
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

    pub(super) fn wrap_into_cell(&mut self) {
        let Some(cell) = self.cell else {
            return;
        };
        for atom in &mut self.atoms {
            if let Some(frac) = cell.fractional(atom.xyz) {
                let wrapped = frac.map(|f| {
                    let w = f.rem_euclid(1.0);
                    if w > 0.999_999 { 0.0 } else { w }
                });
                atom.xyz = cell.cartesian(wrapped);
            }
        }
        self.detect_bonds();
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
        self.atoms = new_atoms;
        self.bonds = new_bonds;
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
            isotopes: Vec::new(),
            masses_amu: Vec::new(),
            charge,
            multiplicity,
            drawing_atoms,
        };
        frame.validate().ok()?;
        Some(frame)
    }

    pub(super) fn to_reshiki_document(
        &self,
        rotation: [f32; 4],
        repeat: [u8; 3],
        style: models3d::Style,
        look: models3d::Look,
        canvas_theme: reshiki::canvas_theme::CanvasTheme,
    ) -> Document {
        let mut doc = Document {
            canvas_theme,
            ..Default::default()
        };
        let center = self.center_of_mass();
        let scale_2d = 28.0_f32;
        let mut placed = Vec::with_capacity(self.atoms.len());
        for atom in &self.atoms {
            let p2d = World::new(
                ((atom.xyz[0] - center[0]) as f32) * scale_2d,
                -((atom.xyz[1] - center[1]) as f32) * scale_2d,
            );
            let id = doc.add_atom(&atom.element, p2d);
            if let Some(a) = doc.atom_mut(id) {
                a.charge = i32::from(atom.charge);
            }
            placed.push(Placed {
                id,
                xyz: atom.xyz.map(|v| v as f32),
            });
        }
        for bond in &self.bonds {
            if let (Some(a), Some(b)) = (placed.get(bond.a), placed.get(bond.b)) {
                doc.add_bond(a.id, b.id, bond.order.clamp(1, 3), "plain");
            }
        }
        let mut model = Model3d::new(&doc, placed, Vec::new(), ForceField::Mmff94s);
        model.display = Display::ThreeD;
        model.rotation = rotation;
        model.style = style;
        model.look = look;
        model.size = 180.0;
        model.notes.push(format!("studio_name:{}", self.name));
        if let Some(lattice) = self.cell {
            model.cell = Some(lattice.to_cell(Vec::new()));
            model.repeat = repeat.map(|r| r.clamp(1, 5));
        }
        doc.models.push(model);
        models3d::require_version(&mut doc);
        doc
    }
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
