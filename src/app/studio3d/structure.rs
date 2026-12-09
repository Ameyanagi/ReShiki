//! 3D molecular and periodic structure state, lattice math, supercells, presets,
//! and round-trip conversion with ReShiki `Document` / `Model3d`.
use reshiki::document::{Document, Point as World};
use reshiki::models3d::{self, Cell, Crossing, Display, ForceField, Model3d, Placed};
use reshiki::qcdata::Frame;
use std::collections::BTreeMap;

/// Maximum atoms allowed when baking a supercell in the POC.
pub(super) const MAX_STUDIO_ATOMS: usize = 2_000;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Atom3 {
    pub element: String,
    pub xyz: [f64; 3],
    pub charge: i8,
    /// Original 2D drawing atom ID when opened from a ReShiki document.
    pub source: Option<u64>,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Bond3 {
    pub a: usize,
    pub b: usize,
    pub order: u8,
}

#[derive(Debug, Clone, Copy, PartialEq)]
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

    /// Build a standard crystallographic lattice (a along +x, b in xy plane).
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

    /// Returns `[a, b, c, alpha_deg, beta_deg, gamma_deg]`.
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

    /// Reciprocal lattice vectors (with 2π factor, in Å⁻¹).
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

    /// Minimum-image displacement vector from `p` to `q`.
    pub(super) fn minimum_image(&self, p: [f64; 3], q: [f64; 3]) -> [f64; 3] {
        let d = sub3(q, p);
        let Some(mut df) = self.fractional(d) else {
            return d;
        };
        for comp in &mut df {
            *comp -= comp.round();
        }
        self.cartesian(df)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Structure {
    pub name: String,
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
    pub(super) const MOLECULES: [Self; 4] = [
        Self::Benzene,
        Self::Caffeine,
        Self::Ferrocene,
        Self::Ethanol,
    ];

    pub(super) const CRYSTALS: [Self; 5] = [
        Self::NaCl,
        Self::Silicon,
        Self::TiO2Rutile,
        Self::CsPbI3Perovskite,
        Self::Pt111Slab,
    ];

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
            Self::Benzene => "Benzene (C6H6)",
            Self::Caffeine => "Caffeine (C8H10N4O2)",
            Self::Ferrocene => "Ferrocene (Fe(C5H5)2)",
            Self::Ethanol => "Ethanol (C2H6O)",
            Self::NaCl => "NaCl rock-salt (cubic)",
            Self::Silicon => "Silicon diamond (cubic)",
            Self::TiO2Rutile => "TiO2 rutile (tetragonal)",
            Self::CsPbI3Perovskite => "CsPbI3 perovskite (cubic)",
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
        }
        s
    }

    /// Build a studio structure from an existing `Model3d` in a ReShiki `Document`.
    /// Uses `frame_positions` and `frame_sources` so generated models with local
    /// indices and imported models with live IDs both round-trip accurately.
    pub(super) fn from_document_model(doc: &Document, model_index: usize) -> Option<Self> {
        let model = doc.models.get(model_index)?;
        let positions = model.frame_positions();
        let sources = model.frame_sources();
        if positions.is_empty() {
            return None;
        }

        // Map geometry-slot index -> symbol & charge using Document + Generated snapshot.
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

        // Build atoms in frame order.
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
            });
        }

        // Recover bonds from drawing + model hydrogens.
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
        // Attach model-only hydrogens to their parent slot.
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
        let mut s = Self {
            name: if cell.is_some() {
                "Crystal structure".into()
            } else {
                "Drawing molecule".into()
            },
            atoms,
            bonds,
            cell,
            notes: model.notes.clone(),
        };
        if s.bonds.is_empty() && s.atoms.len() > 1 {
            s.detect_bonds();
        }
        Some(s)
    }

    /// Lift a 2D drawing selection (without a 3D model yet) into 3D coordinates.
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
        // Convert drawing units (~40 units per C-C bond) to Ångström (~1.5 Å).
        let scale = 1.50 / f64::from(doc.drawing_style.bond_length_world.max(10.0));
        let mut id_to_idx = BTreeMap::new();
        let mut atoms = Vec::with_capacity(selected.len());
        for (idx, atom) in selected.iter().enumerate() {
            id_to_idx.insert(atom.id, idx);
            // Tiny z-ripple prevents coplanar degeneracy during immediate optimization.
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
        Some(Self {
            name: "2D selection".into(),
            atoms,
            bonds,
            cell: None,
            notes: vec!["Lifted from 2D drawing — run Optimize to relax 3D geometry.".into()],
        })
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

    /// Hill-system chemical formula (e.g. `C6H6`, `Na4Cl4`).
    pub(super) fn formula(&self) -> String {
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        for atom in &self.atoms {
            *counts.entry(atom.element.as_str()).or_insert(0) += 1;
        }
        if counts.is_empty() {
            return "Empty".into();
        }
        let mut out = String::new();
        let has_carbon = counts.contains_key("C");
        let push_sym = |out: &mut String, sym: &str, count: usize| {
            out.push_str(sym);
            if count > 1 {
                out.push_str(&count.to_string());
            }
        };
        if has_carbon {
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
        } else {
            for (sym, &count) in &counts {
                push_sym(&mut out, sym, count);
            }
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

    pub(super) fn molar_mass(&self) -> f64 {
        self.atoms.iter().map(|a| element_mass(&a.element)).sum()
    }

    /// Crystal density in g/cm³ when periodic.
    pub(super) fn density_g_cm3(&self) -> Option<f64> {
        let vol = self.cell.as_ref()?.volume();
        if vol <= 1e-6 {
            return None;
        }
        // 1 amu / Å³ = 1.6605390666 g/cm³
        Some(self.molar_mass() * 1.660_539_066_6 / vol)
    }

    /// Auto-detect covalent bonds (minimum-image aware when periodic).
    pub(super) fn detect_bonds(&mut self) {
        self.bonds.clear();
        let n = self.atoms.len();
        for i in 0..n {
            let Some(ai) = self.atoms.get(i) else {
                continue;
            };
            let ri = f64::from(element_info(&ai.element).1);
            for j in (i + 1)..n {
                let Some(aj) = self.atoms.get(j) else {
                    continue;
                };
                let rj = f64::from(element_info(&aj.element).1);
                let dist = self.distance_between(ai.xyz, aj.xyz);
                let max_bond = (ri + rj) * 1.18 + 0.12;
                if dist > 0.4 && dist <= max_bond {
                    self.bonds.push(Bond3 {
                        a: i,
                        b: j,
                        order: 1,
                    });
                }
            }
        }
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

    /// Materialize an `na × nb × nc` supercell into real atoms & updated lattice.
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
                        });
                    }
                }
            }
        }
        self.atoms = new_atoms;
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

    /// Add vacuum padding along lattice axis `0=a, 1=b, 2=c`, preserving atom Cartesian
    /// coordinates along the slab normal and centering them in the expanded cell.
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
        // Shift atoms by half the added vacuum along the axis so the slab stays centered.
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
                let wrapped = frac.map(|f| f.rem_euclid(1.0));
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
        // Build a bounding box with 6 Å vacuum margin around current atoms.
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
        self.center_in_cell_or_origin();
    }

    pub(super) fn add_atom(
        &mut self,
        element: &str,
        xyz: [f64; 3],
        bond_to: Option<usize>,
    ) -> usize {
        let idx = self.atoms.len();
        self.atoms.push(Atom3 {
            element: clean_element(element),
            xyz,
            charge: 0,
            source: None,
            label: String::new(),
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
        if let Some(existing) = self
            .bonds
            .iter_mut()
            .find(|bond| bond.a == lo && bond.b == hi)
        {
            if existing.order == order {
                existing.order = (existing.order % 3) + 1;
            } else {
                existing.order = order.clamp(1, 3);
            }
        } else {
            self.bonds.push(Bond3 {
                a: lo,
                b: hi,
                order: order.clamp(1, 3),
            });
        }
    }

    pub(super) fn remove_bond(&mut self, a: usize, b: usize) {
        let (lo, hi) = if a < b { (a, b) } else { (b, a) };
        self.bonds.retain(|bond| !(bond.a == lo && bond.b == hi));
    }

    pub(super) fn delete_atoms(&mut self, indices: &[usize]) {
        if indices.is_empty() {
            return;
        }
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
        let sym = clean_element(element);
        for &idx in indices {
            if let Some(atom) = self.atoms.get_mut(idx) {
                atom.element = sym.clone();
            }
        }
    }

    pub(super) fn set_bond_length(&mut self, a: usize, b: usize, target_angstrom: f64) -> bool {
        if a == b || !target_angstrom.is_finite() || target_angstrom <= 0.3 {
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
        if let Some(atom_b) = self.atoms.get_mut(b) {
            atom_b.xyz = add3(atom_b.xyz, delta);
            true
        } else {
            false
        }
    }

    /// Add valence-filling hydrogens to C, N, O, S, P, B, Si atoms.
    pub(super) fn add_hydrogens(&mut self) -> usize {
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

    /// Build a fresh `qcdata::Frame` for `reshiki::qc_input::write`.
    pub(super) fn to_qc_frame(&self, charge: i32, multiplicity: u32) -> Option<Frame> {
        if self.atoms.is_empty() {
            return None;
        }
        let numbers: Vec<u8> = self
            .atoms
            .iter()
            .map(|a| element_info(&a.element).0.max(1))
            .collect();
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

    /// Build a standalone `Document` containing a `Model3d` matching this structure,
    /// used both for "ReShiki Figure Look" preview and for applying topology-changed
    /// structures back into ReShiki.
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
        if let Some(lattice) = self.cell {
            model.cell = Some(lattice.to_cell(Vec::new()));
            model.repeat = repeat.map(|r| r.clamp(1, 5));
        }
        doc.models.push(model);
        models3d::require_version(&mut doc);
        doc
    }
}

/// Generate `count` well-separated unit vectors avoiding `existing` bond directions.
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

/// Returns `(atomic_number, covalent_radius_angstrom, vdw_radius_angstrom)`.
pub(super) fn element_info(symbol: &str) -> (u8, f32, f32) {
    match symbol {
        "H" => (1, 0.31, 1.20),
        "He" => (2, 0.28, 1.40),
        "Li" => (3, 1.28, 1.82),
        "Be" => (4, 0.96, 1.53),
        "B" => (5, 0.84, 1.92),
        "C" => (6, 0.76, 1.70),
        "N" => (7, 0.71, 1.55),
        "O" => (8, 0.66, 1.52),
        "F" => (9, 0.57, 1.47),
        "Na" => (11, 1.66, 2.27),
        "Mg" => (12, 1.41, 1.73),
        "Al" => (13, 1.21, 1.84),
        "Si" => (14, 1.11, 2.10),
        "P" => (15, 1.07, 1.80),
        "S" => (16, 1.05, 1.80),
        "Cl" => (17, 1.02, 1.75),
        "K" => (19, 2.03, 2.75),
        "Ca" => (20, 1.76, 2.31),
        "Ti" => (22, 1.60, 2.11),
        "Cr" => (24, 1.39, 2.06),
        "Mn" => (25, 1.39, 2.05),
        "Fe" => (26, 1.32, 2.04),
        "Co" => (27, 1.26, 2.00),
        "Ni" => (28, 1.24, 1.97),
        "Cu" => (29, 1.32, 1.96),
        "Zn" => (30, 1.22, 2.01),
        "Br" => (35, 1.20, 1.85),
        "Ru" => (44, 1.46, 2.07),
        "Rh" => (45, 1.42, 2.05),
        "Pd" => (46, 1.39, 2.05),
        "Ag" => (47, 1.45, 2.11),
        "I" => (53, 1.39, 1.98),
        "Cs" => (55, 2.44, 3.43),
        "Ir" => (77, 1.41, 2.13),
        "Pt" => (78, 1.36, 2.13),
        "Au" => (79, 1.36, 2.14),
        "Pb" => (82, 1.46, 2.02),
        _ => (6, 1.10, 1.80),
    }
}

pub(super) fn element_mass(symbol: &str) -> f64 {
    match symbol {
        "H" => 1.008,
        "B" => 10.81,
        "C" => 12.011,
        "N" => 14.007,
        "O" => 15.999,
        "F" => 18.998,
        "Na" => 22.990,
        "Mg" => 24.305,
        "Al" => 26.982,
        "Si" => 28.085,
        "P" => 30.974,
        "S" => 32.06,
        "Cl" => 35.45,
        "K" => 39.098,
        "Ca" => 40.078,
        "Ti" => 47.867,
        "Fe" => 55.845,
        "Co" => 58.933,
        "Ni" => 58.693,
        "Cu" => 63.546,
        "Zn" => 65.38,
        "Br" => 79.904,
        "Ru" => 101.07,
        "Rh" => 102.91,
        "Pd" => 106.42,
        "Ag" => 107.87,
        "I" => 126.90,
        "Cs" => 132.91,
        "Pt" => 195.08,
        "Au" => 196.97,
        "Pb" => 207.2,
        _ => 12.0,
    }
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
    }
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
    for (ring, z) in [(0usize, z_ring), (1usize, -z_ring)] {
        let offset = if ring == 0 { 0.0 } else { 0.0 }; // Eclipsed D5h
        for k in 0..5 {
            let th = offset + f64::from(k) * std::f64::consts::TAU / 5.0;
            atoms.push(atom("C", [r_c * th.cos(), r_c * th.sin(), z]));
        }
        for k in 0..5 {
            let th = offset + f64::from(k) * std::f64::consts::TAU / 5.0;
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
        atoms,
        bonds,
        cell: None,
        notes: vec!["Eclipsed D5h organometallic sandwich complex.".into()],
    }
}

fn preset_caffeine() -> Structure {
    let atoms = vec![
        atom("N", [-1.32, 0.56, 0.0]),
        atom("C", [-0.14, 1.28, 0.0]),
        atom("N", [1.05, 0.58, 0.0]),
        atom("C", [1.08, -0.80, 0.0]),
        atom("C", [-0.15, -1.46, 0.0]),
        atom("C", [-1.33, -0.82, 0.0]),
        atom("N", [-0.45, -2.80, 0.0]),
        atom("C", [-1.78, -2.93, 0.0]),
        atom("N", [-2.37, -1.73, 0.0]),
        atom("O", [-0.12, 2.50, 0.0]),
        atom("O", [2.15, -1.40, 0.0]),
        atom("C", [-2.61, 1.26, 0.04]),
        atom("C", [2.32, 1.30, -0.04]),
        atom("C", [-3.80, -1.55, 0.03]),
        atom("H", [-2.31, -3.88, 0.0]),
        atom("H", [-3.40, 0.52, -0.08]),
        atom("H", [-2.70, 1.98, -0.78]),
        atom("H", [-2.71, 1.79, 0.99]),
        atom("H", [3.13, 0.58, 0.08]),
        atom("H", [2.39, 2.02, 0.78]),
        atom("H", [2.41, 1.83, -0.99]),
        atom("H", [-4.05, -0.50, 0.16]),
        atom("H", [-4.24, -1.94, -0.89]),
        atom("H", [-4.21, -2.11, 0.87]),
    ];
    let mut s = Structure {
        name: "Caffeine".into(),
        atoms,
        bonds: Vec::new(),
        cell: None,
        notes: vec!["Purine alkaloid scaffold (C8H10N4O2).".into()],
    };
    s.detect_bonds();
    s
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
        name: "NaCl (Fm-3m)".into(),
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
        name: "Silicon (Fd-3m)".into(),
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
        name: "TiO2 Rutile (P42/mnm)".into(),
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
        name: "CsPbI3 Perovskite (Pm-3m)".into(),
        atoms,
        bonds: Vec::new(),
        cell: Some(cell),
        notes: vec!["Cubic halide perovskite unit cell, a = 6.290 Å.".into()],
    }
}

fn preset_pt111_slab() -> Structure {
    // 2×2 3-layer Pt(111) slab with 12 Å vacuum and an on-top CO adsorbate.
    let d_nn = 2.775;
    let a = 2.0 * d_nn;
    let c = 18.0;
    let cell = Lattice::from_parameters(a, a, c, 90.0, 90.0, 120.0).unwrap_or(Lattice {
        vectors: [[a, 0.0, 0.0], [-0.5 * a, 0.866_025 * a, 0.0], [0.0, 0.0, c]],
    });
    let dz = d_nn * (2.0_f64 / 3.0).sqrt();
    let layer_offsets: [(f64, f64, f64); 3] = [
        (0.0, 0.0, 2.0),
        (1.0 / 6.0, 1.0 / 6.0, 2.0 + dz),
        (2.0 / 6.0, 2.0 / 6.0, 2.0 + 2.0 * dz),
    ];
    let mut atoms = Vec::with_capacity(14);
    for (ox, oy, z) in layer_offsets {
        for ix in 0..2 {
            for iy in 0..2 {
                let fx = ox + f64::from(ix) * 0.5;
                let fy = oy + f64::from(iy) * 0.5;
                let xy = cell.cartesian([fx, fy, 0.0]);
                atoms.push(atom("Pt", [xy[0], xy[1], z]));
            }
        }
    }
    // CO adsorbed atop the first top-layer Pt atom.
    if let Some(top_pt) = atoms.get(8).map(|a3| a3.xyz) {
        atoms.push(atom("C", [top_pt[0], top_pt[1], top_pt[2] + 1.85]));
        atoms.push(atom("O", [top_pt[0], top_pt[1], top_pt[2] + 3.00]));
    }
    Structure {
        name: "Pt(111) 2×2 + CO".into(),
        atoms,
        bonds: Vec::new(),
        cell: Some(cell),
        notes: vec!["3-layer Pt(111) slab with ~11 Å vacuum and atop CO adsorbate.".into()],
    }
}
