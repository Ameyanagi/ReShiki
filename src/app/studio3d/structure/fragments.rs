//! Element and fragment placement, valence and hydrogen completion.
use super::images::BondedNeighbor;
use super::{
    Atom3, Bond3, ElementGeometry, ElementPlacement, FragmentKind, ImageBond, Structure, add3,
    clean_element, cross3, dot3, element_info, is_metal_element, len3, lookup_atomic_number,
    pair_bond_cutoff, scale3, should_skip_ionic_pair, sub3,
};

impl Atom3 {
    /// Target for both hydrogen completion and trimming after atom replacement.
    fn hydrogen_valence(&self) -> Option<i32> {
        self.ion_valence().or(match self.element.as_str() {
            "H" | "F" | "Cl" | "Br" | "I" => Some(1),
            "O" | "S" | "Se" => Some(2),
            "N" | "P" | "As" | "B" | "Al" => Some(3),
            "C" | "Si" | "Ge" => Some(4),
            _ => None,
        })
    }

    /// Manual edits allow higher valences for selected elements. Charged
    /// sites keep the same isoelectronic limit as hydrogen completion.
    fn manual_valence(&self) -> Option<i32> {
        match (self.element.as_str(), self.charge) {
            ("Be" | "Mg", _) => Some(2),
            ("Al", 0) => Some(4),
            ("P" | "As", 0) => Some(5),
            ("S" | "Se", 0) => Some(6),
            _ => self.hydrogen_valence(),
        }
    }

    /// Use the chemistry core's isoelectronic default for main-group ions.
    /// Neutral sites retain separate limits for automatic and manual placement.
    fn ion_valence(&self) -> Option<i32> {
        if self.charge == 0 {
            return None;
        }
        let z = lookup_atomic_number(&self.element)?;
        match z {
            1 => Some(0),
            5..=9 | 13..=17 | 31..=35 | 49..=53 => {
                let effective = usize::from(z).checked_add_signed(-isize::from(self.charge))?;
                reshiki::chemistry::ELEMENTS
                    .get(effective)?
                    .valences
                    .first()
                    .copied()
                    .filter(|&v| v >= 0)
            }
            _ => None,
        }
    }
}

/// Selectable attachment position on a 3D Studio fragment template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) struct FragmentAttachOption {
    /// `None` uses the fragment's default attachment (atom 0, η⁵ centroid for Cp, or κ²-N,N' for Bipy).
    /// `Some(idx)` attaches through heavy atom `idx` of the fragment's base geometry.
    pub site: Option<usize>,
    /// Human-readable label shown in the fragment attachment picker.
    pub label: &'static str,
    /// Base heavy-atom index for the clickable hotspot on the 2D drawing (`None` for η⁵/κ² centroid).
    pub hotspot_atom: Option<usize>,
}

impl FragmentKind {
    /// Available attachment positions for this fragment (first entry is always the default).
    pub(in super::super) fn attach_options(self) -> &'static [FragmentAttachOption] {
        const fn opt(
            site: Option<usize>,
            label: &'static str,
            hotspot_atom: Option<usize>,
        ) -> FragmentAttachOption {
            FragmentAttachOption {
                site,
                label,
                hotspot_atom,
            }
        }
        match self {
            Self::Pyridyl => {
                const {
                    &[
                        opt(None, "4-pyridyl", Some(0)),
                        opt(Some(1), "3-pyridyl", Some(1)),
                        opt(Some(2), "2-pyridyl", Some(2)),
                        opt(Some(4), "2-pyridyl", Some(4)),
                        opt(Some(5), "3-pyridyl", Some(5)),
                    ]
                }
            }
            Self::Naphthyl => {
                const {
                    &[
                        opt(None, "2-naphthyl (β)", Some(0)),
                        opt(Some(5), "1-naphthyl (α)", Some(5)),
                        opt(Some(2), "1-naphthyl (α)", Some(2)),
                        opt(Some(6), "1-naphthyl (α)", Some(6)),
                        opt(Some(9), "1-naphthyl (α)", Some(9)),
                        opt(Some(1), "2-naphthyl (β)", Some(1)),
                        opt(Some(7), "2-naphthyl (β)", Some(7)),
                        opt(Some(8), "2-naphthyl (β)", Some(8)),
                    ]
                }
            }
            Self::Indolyl => {
                const {
                    &[
                        opt(None, "3-indolyl", Some(0)),
                        opt(Some(1), "2-indolyl", Some(1)),
                        opt(Some(2), "1-indolyl (N)", Some(2)),
                        opt(Some(8), "4-indolyl", Some(8)),
                        opt(Some(7), "5-indolyl", Some(7)),
                        opt(Some(6), "6-indolyl", Some(6)),
                        opt(Some(5), "7-indolyl", Some(5)),
                    ]
                }
            }
            Self::Carboxyl => {
                const {
                    &[
                        opt(None, "−COOH (at C)", Some(0)),
                        opt(Some(2), "−OCHO (at O)", Some(2)),
                    ]
                }
            }
            Self::Methoxy => {
                const {
                    &[
                        opt(None, "−OCH₃ (at O)", Some(0)),
                        opt(Some(1), "−CH₂OH (at C)", Some(1)),
                    ]
                }
            }
            Self::Acetyl => {
                const {
                    &[
                        opt(None, "−COCH₃ (at C=O)", Some(0)),
                        opt(Some(1), "−CH₂CHO (at CH₂)", Some(1)),
                    ]
                }
            }
            Self::Isopropyl => {
                const {
                    &[
                        opt(None, "isopropyl (2° C)", Some(0)),
                        opt(Some(1), "n-propyl (1° C)", Some(1)),
                        opt(Some(5), "n-propyl (1° C)", Some(5)),
                    ]
                }
            }
            Self::TertButyl => {
                const {
                    &[
                        opt(None, "tert-butyl (3° C)", Some(0)),
                        opt(Some(1), "isobutyl (1° C)", Some(1)),
                        opt(Some(5), "isobutyl (1° C)", Some(5)),
                        opt(Some(9), "isobutyl (1° C)", Some(9)),
                    ]
                }
            }
            Self::Carbonyl => {
                const {
                    &[
                        opt(None, "κC (C-bound)", Some(0)),
                        opt(Some(1), "κO (O-bound)", Some(1)),
                    ]
                }
            }
            Self::Cp => {
                const {
                    &[
                        opt(None, "η⁵ (ring)", None),
                        opt(Some(0), "η¹ (σ-C)", Some(0)),
                    ]
                }
            }
            Self::Bipy => {
                const {
                    &[
                        opt(None, "κ²-N,N′ (chelate)", None),
                        opt(Some(0), "κ¹-N (mono)", Some(0)),
                        opt(Some(3), "4-bipy (C4)", Some(3)),
                        opt(Some(2), "5-bipy (C5)", Some(2)),
                        opt(Some(1), "6-bipy (C6)", Some(1)),
                        opt(Some(4), "3-bipy (C3)", Some(4)),
                    ]
                }
            }
            _ => const { &[opt(None, "Default", Some(0))] },
        }
    }

    pub(in super::super) fn active_site_label(self, site: Option<usize>) -> &'static str {
        self.attach_options()
            .iter()
            .find(|o| o.site == site)
            .map_or("Default", |o| o.label)
    }

    /// Distance along the attachment axis to the root, ring center or donor midpoint.
    #[cfg(test)]
    pub(in super::super) fn attachment_offset(self, element: &str) -> f64 {
        self.attachment_offset_at(element, None)
    }

    /// Distance along the attachment axis to the root, ring center or donor midpoint.
    pub(in super::super) fn attachment_offset_at(self, element: &str, site: Option<usize>) -> f64 {
        match self {
            Self::Cp if site.is_none() => 1.65,
            Self::Bipy if site.is_none() => 1.5,
            _ => (f64::from(element_info(element).1) + 0.74).clamp(1.35, 2.2),
        }
    }

    /// Substituents that can take the place of an ordinary methyl group.
    #[cfg(test)]
    pub(in super::super) fn replaces_methyl(self) -> bool {
        self.replaces_methyl_at(None)
    }

    pub(in super::super) fn replaces_methyl_at(self, site: Option<usize>) -> bool {
        self != Self::Methyl
            && !self.requires_metal_at(site)
            && (self.category() != super::FragmentCategory::Ligands || site.is_some())
    }

    pub(in super::super) fn target_label_at(
        self,
        idx: usize,
        symbol: &str,
        replace: bool,
        site: Option<usize>,
    ) -> String {
        let number = idx + 1;
        let group = if site.is_some() {
            self.active_site_label(site)
        } else {
            self.label()
        };
        if replace {
            let site_name = if symbol == "C" { "CH₃" } else { "H" };
            format!("Replace {site_name} #{number} with {group}")
        } else {
            format!("Attach {group} to {symbol} #{number}")
        }
    }
}

/// Ghost preview geometry for Element Fragment placement, matching `place_element_fragment`.
pub(in super::super) struct ElementPreview {
    pub atoms: Vec<(String, [f64; 3])>,
    pub bonds: Vec<(usize, usize, u8)>,
    pub parent_pos: Option<[f64; 3]>,
    pub parent_order: u8,
}

/// Unwrapped geometry shared by the placement preview and the final edit.
/// A free template is relative to the cursor. Attached sites are absolute.
pub(in super::super) struct FragmentPlan {
    pub atoms: Vec<(&'static str, [f64; 3])>,
    pub bonds: Vec<(usize, usize, u8)>,
    pub contacts: &'static [usize],
    pub parent_pos: [f64; 3],
    pub center: [f64; 3],
    parent_idx: Option<usize>,
    parent_image: [i8; 3],
    /// Every atom the commit deletes, the replaced site first.
    pub removed: Vec<usize>,
}

impl Structure {
    pub(in super::super) fn methyl_replacement_at(
        &self,
        idx: usize,
        kind: FragmentKind,
        site: Option<usize>,
    ) -> bool {
        kind.replaces_methyl_at(site) && self.terminal_methyl(idx).is_some()
    }

    #[cfg(test)]
    pub(in super::super) fn fragment_attachment_error(
        &self,
        idx: usize,
        kind: FragmentKind,
    ) -> Option<&'static str> {
        self.fragment_attachment_error_at(idx, kind, None)
    }

    pub(in super::super) fn fragment_attachment_error_at(
        &self,
        idx: usize,
        kind: FragmentKind,
        site: Option<usize>,
    ) -> Option<&'static str> {
        let Some(atom) = self.atoms.get(idx) else {
            return Some("Select an atom to attach a fragment");
        };
        if kind.replaces_methyl_at(site) && self.terminal_methyl(idx).is_some() {
            return None;
        }
        let mut parent = atom;
        if atom.element == "H" {
            match self.bonded_neighbors(idx).as_slice() {
                [] => {}
                [nb] => parent = self.atoms.get(nb.index)?,
                _ => return Some("Choose a terminal hydrogen to replace"),
            }
        }
        if kind.requires_metal_at(site) && !is_metal_element(&parent.element) {
            return Some("Choose a metal for this ligand");
        }
        if atom.element == "H" {
            return None;
        }
        self.attachment_valence(idx)
            .is_some_and(|remaining| remaining < 1)
            .then_some("Selected atom has no open valence")
    }

    /// Compute the optimal unit direction for adding a new bond/valence to atom `idx`,
    /// following VSEPR geometry (0..3 neighbors) and spherical open-hemisphere maximization
    /// (4+ neighbors, e.g. surface terrace atoms on slabs).
    pub(in super::super) fn best_open_valence_dir(&self, idx: usize) -> [f64; 3] {
        self.open_direction(idx, &self.bonded_neighbors(idx))
    }

    fn open_direction(&self, idx: usize, neighbors: &[BondedNeighbor]) -> [f64; 3] {
        let Some(anchor) = self.atoms.get(idx) else {
            return [1.0, 0.0, 0.0];
        };
        let mut dirs: Vec<[f64; 3]> = Vec::new();
        let mut max_order = 1;
        for nb in neighbors {
            max_order = max_order.max(nb.valence_units.div_ceil(2));
            let length = len3(nb.delta);
            if length > 1e-6 {
                dirs.push(scale3(nb.delta, 1. / length));
            }
        }
        // For periodic slabs/crystals, also consider periodic neighbor images so surface atoms
        // point cleanly into the vacuum hemisphere (+z).
        if let Some(cell) = self.cell
            && self.atoms.len() <= 400
        {
            let image = reshiki::materials3d::minimum_image_search(Some(cell.vectors));
            for (j, nb) in self.atoms.iter().enumerate() {
                // A closer copy must not override the explicitly bonded images.
                if j == idx
                    || neighbors.iter().any(|bonded| bonded.index == j)
                    || should_skip_ionic_pair(&anchor.element, &nb.element)
                {
                    continue;
                }
                let cutoff = pair_bond_cutoff(&anchor.element, &nb.element);
                let d = image(sub3(nb.xyz, anchor.xyz));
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
        let trigonal = max_order == 2
            || matches!(
                (anchor.element.as_str(), anchor.charge),
                ("B" | "Al", 0) | ("C" | "Si", 1)
            );
        if dirs.len() == 1
            && let Some(&u) = dirs.first()
        {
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
            let (cos_a, sin_a) = if trigonal {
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
            if max_order >= 3 || trigonal {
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
                // At a shallow marked pyramid the three directions nearly
                // cancel. Put the new H opposite the third substituent.
                let flip = anchor.group_source == Some(super::GroupSource::MarkedDrawing)
                    && dot3(normal_raw, u2) > 0.;
                return scale3(normal_raw, if flip { -1.0 } else { 1.0 } / n_len);
            }
        }
        // Fibonacci sphere search maximizing minimum angular separation from all neighbors.
        let samples = 64usize;
        let golden = std::f64::consts::PI * (3.0 - 5.0_f64.sqrt());
        // Include the exact direction opposite a symmetric set of contacts (e.g. η⁵-Cp).
        let sum = dirs.iter().copied().fold([0.; 3], add3);
        let mut best_dir = scale3(sum, -1. / len3(sum).max(1e-6));
        let clearance = |u| {
            dirs.iter()
                .map(|&d| -dot3(u, d))
                .fold(f64::INFINITY, f64::min)
        };
        let mut best_score = if len3(sum) > 1e-6 {
            clearance(best_dir)
        } else {
            f64::NEG_INFINITY
        };
        for k in 0..samples {
            let y = 1.0 - (f64::from(k as u32) + 0.5) * (2.0 / samples as f64);
            let r = (1.0 - y * y).max(0.0).sqrt();
            let theta = golden * f64::from(k as u32);
            let cand = [r * theta.cos(), r * theta.sin(), y];
            let score = clearance(cand);
            if score > best_score {
                best_score = score;
                best_dir = cand;
            }
        }
        best_dir
    }

    /// Approximate covalent lengths for placement and the harmonic preview.
    pub(in super::super) fn covalent_distance(e1: &str, e2: &str, order: u8) -> f64 {
        let ra = f64::from(element_info(e1).1);
        let rb = f64::from(element_info(e2).1);
        let shrink = match order {
            4 | 7 => 0.92,
            2 => 0.89,
            3 => 0.81,
            6 => 0.76,
            _ => 1.0,
        };
        (ra + rb) * shrink
    }

    pub(in super::super) fn ideal_attach_distance(e1: &str, e2: &str, order: u8) -> f64 {
        Self::covalent_distance(e1, e2, order).clamp(0.74, 2.75)
    }

    pub(in super::super) fn bond_order_sum(&self, idx: usize) -> i32 {
        self.bonded_neighbors(idx)
            .iter()
            .map(|nb| nb.valence_units)
            .sum::<u32>()
            .div_ceil(2) as i32
    }

    pub(in super::super) fn remaining_valence(&self, idx: usize) -> Option<i32> {
        Some(self.atoms.get(idx)?.manual_valence()? - self.bond_order_sum(idx))
    }

    /// Metal coordination is independent of the hydrogen valence, even for ions.
    pub(in super::super) fn attachment_valence(&self, idx: usize) -> Option<i32> {
        if is_metal_element(&self.atoms.get(idx)?.element) {
            return None;
        }
        self.remaining_valence(idx)
    }

    /// The scaffold bond and atoms of an ordinary terminal CH₃ at `idx`, carbon
    /// first. Labeled, charged or frozen sites and protected hydrogens do not count.
    pub(super) fn terminal_methyl(&self, idx: usize) -> Option<(BondedNeighbor, [usize; 4])> {
        let carbon = self.atoms.get(idx)?;
        if carbon.element != "C" || carbon.charge != 0 || carbon.isotope.is_some() || carbon.frozen
        {
            return None;
        }
        let [h1, h2, h3] =
            <[usize; 3]>::try_from(self.removable_hydrogens(idx).collect::<Vec<_>>()).ok()?;
        let mut others = self
            .bonded_neighbors(idx)
            .into_iter()
            .filter(|nb| ![h1, h2, h3].contains(&nb.index));
        let scaffold = others.next()?;
        let removed = [idx, h1, h2, h3];
        (scaffold.order == 1
            && others.next().is_none()
            && scaffold.index != idx
            && self.atoms.get(scaffold.index)?.element != "H"
            && !self
                .constraints
                .iter()
                .any(|c| c.atoms.iter().any(|i| removed.contains(i))))
        .then_some((scaffold, removed))
    }

    /// GaussView-style **Add Valence** (`+H`): adds one hydrogen atom bonded to `idx`
    /// along the optimal open-valence direction, rejecting already-saturated main-group sites.
    pub(in super::super) fn add_single_valence_h(&mut self, idx: usize) -> Result<usize, String> {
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

    /// After P→metal conversion the contact contributes zero to the donor.
    /// Trim only a lifted H that would leave three ordinary substituents.
    pub(in super::super) fn excess_phosphine_h(&self, bond: Bond3) -> Option<usize> {
        let p = self.atoms.get(bond.a)?;
        let source = p.source?;
        if self.cell.is_some()
            || p.element != "P"
            || p.charge != 0
            || !is_metal_element(&self.atoms.get(bond.b)?.element)
        {
            return None;
        }
        let index = self.removable_hydrogens(bond.a).next()?;
        let h = self.atoms.get(index)?;
        if h.lifted_p_parent != Some(source)
            || !h.label.is_empty()
            || h.magmom != 0.
            || h.layer != super::OniomLayer::None
            || self.constraints.iter().any(|c| c.atoms.contains(&index))
        {
            return None;
        }
        let neighbors = self.bonded_neighbors(bond.a);
        (neighbors.len() == 5
            && neighbors.iter().all(|n| {
                n.index == bond.b
                    || n.index == index
                    || (n.order == 1
                        && self
                            .atoms
                            .get(n.index)
                            .is_some_and(|a| a.element != "H" && !is_metal_element(&a.element)))
            }))
        .then_some(index)
    }

    // Only ordinary terminal H sites can be removed as a side effect of an edit.
    fn removable_hydrogens(&self, parent: usize) -> impl Iterator<Item = usize> + '_ {
        self.bonded_neighbors(parent)
            .into_iter()
            .filter_map(move |nb| {
                let h = self.atoms.get(nb.index)?;
                (nb.order == 1
                    && h.element == "H"
                    && h.source.is_none()
                    && !h.was_drawn_hydrogen
                    && h.isotope.is_none()
                    && h.charge == 0
                    && !h.frozen
                    && self.bonded_neighbors(nb.index).len() == 1)
                    .then_some(nb.index)
            })
    }

    /// Atoms that `kind` deletes when it replaces the ordinary terminal methyl
    /// at `idx`: the carbon, then its three hydrogens. `None` means the usual
    /// hydrogen-replacement and open-valence rules apply to `idx`.
    #[cfg(test)]
    pub(in super::super) fn methyl_replacement(
        &self,
        idx: usize,
        kind: FragmentKind,
    ) -> Option<[usize; 4]> {
        kind.replaces_methyl()
            .then(|| self.terminal_methyl(idx))?
            .map(|(_, atoms)| atoms)
    }

    fn stagger_reference(&self, parent: usize, exclude: Option<usize>) -> Option<[f64; 3]> {
        self.bonded_neighbors(parent)
            .into_iter()
            .find(|nb| Some(nb.index) != exclude && len3(nb.delta) > 1e-6)
            .map(|nb| nb.delta)
    }

    /// Compute exact 3D ghost coordinates for Element Fragment placement without mutating `self`.
    pub(in super::super) fn element_fragment_preview(
        &self,
        element: &str,
        geom: ElementGeometry,
        placement: ElementPlacement,
    ) -> Result<ElementPreview, String> {
        let sym = clean_element(element);
        let h_bond_len = Self::ideal_attach_distance(&sym, "H", 1);
        let build_frame = |dir: [f64; 3], stagger_ref: Option<[f64; 3]>| -> ([f64; 3], [f64; 3]) {
            let mut v = stagger_ref
                .map(|r| sub3(r, scale3(dir, dot3(r, dir))))
                .filter(|p| len3(*p) > 1e-4)
                .map(|p| scale3(p, -1.0 / len3(p)))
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
        let attached_preview = |parent_pos: [f64; 3],
                                new_pos: [f64; 3],
                                dir: [f64; 3],
                                stagger_ref: Option<[f64; 3]>,
                                order: u8|
         -> ElementPreview {
            let mut atoms = vec![(sym.clone(), new_pos)];
            let mut bonds = Vec::new();
            let (v, w) = build_frame(dir, stagger_ref);
            for local in geom.local_ligand_dirs(true) {
                let world_dir = add3(
                    scale3(dir, local[0]),
                    add3(scale3(v, local[1]), scale3(w, local[2])),
                );
                let h_pos = add3(new_pos, scale3(world_dir, h_bond_len));
                bonds.push((0, atoms.len(), 1));
                atoms.push(("H".into(), h_pos));
            }
            ElementPreview {
                atoms,
                bonds,
                parent_pos: Some(parent_pos),
                parent_order: order,
            }
        };

        match placement {
            ElementPlacement::EmptySpace(pos) => {
                let mut atoms = vec![(sym, pos)];
                let mut bonds = Vec::new();
                for d in geom.local_ligand_dirs(false) {
                    let h_pos = add3(pos, scale3(d, h_bond_len));
                    bonds.push((0, atoms.len(), 1));
                    atoms.push(("H".into(), h_pos));
                }
                Ok(ElementPreview {
                    atoms,
                    bonds,
                    parent_pos: None,
                    parent_order: 1,
                })
            }
            ElementPlacement::ReplaceHydrogen(h_idx) => {
                let neighbors = self.bonded_neighbors(h_idx);
                let Some(parent) = neighbors.first() else {
                    let pos = self.atoms.get(h_idx).map_or([0.0; 3], |a| a.xyz);
                    return self.element_fragment_preview(
                        &sym,
                        geom,
                        ElementPlacement::EmptySpace(pos),
                    );
                };
                if neighbors.len() != 1 {
                    return Err("Choose a terminal hydrogen to replace.".into());
                }
                let p_atom = self
                    .atoms
                    .get(parent.index)
                    .ok_or("Parent atom not found")?;
                let h_pos = self
                    .atoms
                    .get(h_idx)
                    .ok_or("Target hydrogen not found")?
                    .xyz;
                let order = geom.attach_bond_order(&sym);
                let extra_needed = i32::from(order) - 1;
                if extra_needed > 0
                    && let Some(rem) = self.attachment_valence(parent.index)
                    && rem < extra_needed
                    && self.removable_hydrogens(parent.index).all(|i| i == h_idx)
                {
                    return Err(format!(
                        "{} #{} has no open valence for double-bonded ={sym}",
                        p_atom.element,
                        parent.index + 1
                    ));
                }
                let parent_pos = add3(h_pos, parent.delta);
                let raw_dir = scale3(parent.delta, -1.);
                let dir = if len3(raw_dir) > 1e-6 {
                    scale3(raw_dir, 1.0 / len3(raw_dir))
                } else {
                    [1.0, 0.0, 0.0]
                };
                let stagger_ref = self.stagger_reference(parent.index, Some(h_idx));
                let bond_len = Self::ideal_attach_distance(&p_atom.element, &sym, order);
                let new_pos = add3(parent_pos, scale3(dir, bond_len));
                Ok(attached_preview(
                    parent_pos,
                    new_pos,
                    dir,
                    stagger_ref,
                    order,
                ))
            }
            ElementPlacement::AttachToAtom(parent_idx)
            | ElementPlacement::AttachAtPos {
                parent: parent_idx, ..
            } => {
                let Some(p_atom) = self.atoms.get(parent_idx) else {
                    return self.element_fragment_preview(
                        &sym,
                        geom,
                        ElementPlacement::EmptySpace([0.0; 3]),
                    );
                };
                let order = geom.attach_bond_order(&sym);
                if let Some(rem) = self.attachment_valence(parent_idx)
                    && rem < i32::from(order)
                {
                    return Err(format!(
                        "{} #{} saturated · click H or Alt-click to replace",
                        p_atom.element,
                        parent_idx + 1
                    ));
                }
                let (dir, new_pos) = match placement {
                    ElementPlacement::AttachAtPos { pos, .. } => {
                        let d = sub3(pos, p_atom.xyz);
                        let l = len3(d);
                        let unit = if l > 1e-6 {
                            scale3(d, 1.0 / l)
                        } else {
                            self.best_open_valence_dir(parent_idx)
                        };
                        let bond_len = Self::ideal_attach_distance(&p_atom.element, &sym, order);
                        (unit, add3(p_atom.xyz, scale3(unit, bond_len)))
                    }
                    _ => {
                        let unit = self.best_open_valence_dir(parent_idx);
                        let bond_len = Self::ideal_attach_distance(&p_atom.element, &sym, order);
                        (unit, add3(p_atom.xyz, scale3(unit, bond_len)))
                    }
                };
                let stagger_ref = self.stagger_reference(parent_idx, None);
                Ok(attached_preview(
                    p_atom.xyz,
                    new_pos,
                    dir,
                    stagger_ref,
                    order,
                ))
            }
            ElementPlacement::ReplaceAtomInPlace(idx) => {
                let pos = self.atoms.get(idx).map_or([0.0; 3], |a| a.xyz);
                Ok(ElementPreview {
                    atoms: vec![(sym, pos)],
                    bonds: Vec::new(),
                    parent_pos: None,
                    parent_order: 1,
                })
            }
        }
    }

    /// GaussView-style **Element Fragment** placement with valence validation:
    /// - `EmptySpace(pos)`: places a complete saturated element fragment (`CH₄`, `NH₃`, `H₂O`, etc.) at `pos`.
    /// - `ReplaceHydrogen(h_idx)`: substitutes a terminal H with the active element fragment in staggered conformation.
    /// - `AttachToAtom(parent_idx)` / `AttachAtPos { parent, pos }`: attaches along VSEPR or exact snap direction.
    /// - `ReplaceAtomInPlace(idx)`: mutates element symbol and trims excess H to match the new valence (e.g. benzene → pyridine).
    pub(in super::super) fn place_element_fragment(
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
                let mut replacement = self.atoms.get(idx).ok_or("Target atom not found")?.clone();
                if replacement.element == sym {
                    return Ok(idx);
                }
                replacement.replace_element(&sym);
                let mut to_remove = Vec::new();
                if !is_metal_element(&sym)
                    && let Some(target) = replacement.hydrogen_valence()
                {
                    let used = self.bond_order_sum(idx);
                    let excess = (used - target).max(0) as usize;
                    to_remove.extend(self.removable_hydrogens(idx).take(excess));
                    // Keep the whole edit atomic, including when only some H sites are protected.
                    if used - to_remove.len() as i32
                        > replacement.manual_valence().unwrap_or(target)
                    {
                        return Err(format!(
                            "Too many bonds for {sym}. Free a valence before replacing this atom."
                        ));
                    }
                }
                self.display_formula = None;
                *self.atoms.get_mut(idx).ok_or("Target atom not found")? = replacement;
                let shift = to_remove.iter().filter(|&&h| h < idx).count();
                self.delete_atoms(&to_remove);
                Ok(idx - shift)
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
                let neighbors = self.bonded_neighbors(h_idx);
                let Some(parent) = neighbors.first() else {
                    let pos = self.atoms.get(h_idx).map_or([0.0; 3], |a| a.xyz);
                    self.delete_atoms(&[h_idx]);
                    return self.place_element_fragment(
                        &sym,
                        geom,
                        ElementPlacement::EmptySpace(pos),
                    );
                };
                if neighbors.len() != 1 {
                    return Err("Choose a terminal hydrogen to replace.".into());
                }
                let mut parent_idx = parent.index;
                let p_atom = self
                    .atoms
                    .get(parent_idx)
                    .ok_or("Parent atom not found")?
                    .clone();
                let h_pos = self
                    .atoms
                    .get(h_idx)
                    .ok_or("Target hydrogen not found")?
                    .xyz;
                let order = geom.attach_bond_order(&sym);
                let extra_needed = i32::from(order) - 1;
                let mut sibling_h_to_drop = None;
                if extra_needed > 0
                    && let Some(rem) = self.attachment_valence(parent_idx)
                    && rem < extra_needed
                {
                    // For `=O` / `=S` substitution on a saturated C–H, drop one sibling H
                    // on the same parent (converting e.g. –CH3 → –CH=O cleanly without 5-valent C).
                    let sib_h = self.removable_hydrogens(parent_idx).find(|&i| i != h_idx);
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
                // Keep the existing cell offset by measuring from the parent's
                // bonded image in the hydrogen's coordinate frame.
                let parent_pos = add3(h_pos, parent.delta);
                let raw_dir = scale3(parent.delta, -1.);
                let dir = if len3(raw_dir) > 1e-6 {
                    scale3(raw_dir, 1.0 / len3(raw_dir))
                } else {
                    [1.0, 0.0, 0.0]
                };
                let stagger_ref = self.stagger_reference(parent_idx, Some(target_h));
                let bond_len = Self::ideal_attach_distance(&p_atom.element, &sym, order);
                let new_pos = add3(parent_pos, scale3(dir, bond_len));
                if let Some(slot) = self.atoms.get_mut(target_h) {
                    slot.replace_element(&sym);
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
                if let Some(rem) = self.attachment_valence(parent_idx)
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
                let stagger_ref = self.stagger_reference(parent_idx, None);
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

    #[cfg(test)]
    pub(in super::super) fn attach_fragment(
        &mut self,
        anchor_idx: Option<usize>,
        kind: FragmentKind,
    ) -> usize {
        self.attach_fragment_at(anchor_idx, [0.0, 0.0, 0.0], kind).0
    }

    #[cfg(test)]
    pub(in super::super) fn fragment_plan(
        &self,
        anchor_idx: Option<usize>,
        kind: FragmentKind,
    ) -> FragmentPlan {
        self.fragment_plan_with_site(anchor_idx, kind, None)
    }

    pub(in super::super) fn fragment_plan_with_site(
        &self,
        anchor_idx: Option<usize>,
        kind: FragmentKind,
        attach_site: Option<usize>,
    ) -> FragmentPlan {
        let mut parent_image = [0; 3];
        let mut removed = Vec::new();
        let (parent_idx, base_pos, dir) = if let Some(idx) = anchor_idx
            && let Some(anchor) = self.atoms.get(idx)
        {
            let site = if anchor.element == "H" {
                <[_; 1]>::try_from(self.bonded_neighbors(idx))
                    .ok()
                    .map(|[nb]| (nb, vec![idx]))
            } else {
                kind.replaces_methyl_at(attach_site)
                    .then(|| self.terminal_methyl(idx))
                    .flatten()
                    .map(|(nb, atoms)| (nb, atoms.to_vec()))
            };
            if let Some((nb, atoms)) = site {
                // The root follows the replaced site's bond in that site's image.
                parent_image = nb.image;
                removed = atoms;
                let unit = scale3(nb.delta, -1. / len3(nb.delta).max(1e-6));
                (Some(nb.index), add3(anchor.xyz, nb.delta), unit)
            } else {
                (Some(idx), anchor.xyz, self.best_open_valence_dir(idx))
            }
        } else {
            (None, [0.; 3], [1.0, 0.0, 0.0])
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
            kind.attachment_offset_at(&pa.element, attach_site)
        } else {
            0.0
        };

        type LocalAtoms = Vec<(&'static str, [f64; 3])>;
        type LocalBonds = Vec<(usize, usize, u8)>;
        let (mut atoms, mut bonds): (LocalAtoms, LocalBonds) = match kind {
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
            FragmentKind::Ethyl
            | FragmentKind::Isopropyl
            | FragmentKind::TertButyl
            | FragmentKind::Acetyl => {
                let root = [bond_len, 0., 0.];
                let mut atoms = vec![("C", root)];
                let mut bonds = Vec::new();
                let acetyl = kind == FragmentKind::Acetyl;
                let methyls = match kind {
                    FragmentKind::TertButyl => 3,
                    FragmentKind::Isopropyl => 2,
                    _ => 1,
                };
                // The attachment points down −X. Space the remaining arms at
                // 109.47° around sp³ carbon, or 120° for planar acetyl.
                let x: f64 = if acetyl { 0.5 } else { 1. / 3. };
                let radial = (1. - x * x).sqrt();
                let arms = if acetyl { 2 } else { 3 };
                for k in 0..arms {
                    let theta = f64::from(k) * std::f64::consts::TAU / f64::from(arms);
                    let (sin, cos) = theta.sin_cos();
                    let axis = [x, radial * cos, radial * sin];
                    let at = atoms.len();
                    if k >= methyls {
                        let (element, length, order) = if acetyl {
                            ("O", 1.22, 2)
                        } else {
                            ("H", 1.09, 1)
                        };
                        atoms.push((element, add3(root, scale3(axis, length))));
                        bonds.push((0, at, order));
                        continue;
                    }
                    let carbon = add3(root, scale3(axis, if acetyl { 1.50 } else { 1.53 }));
                    atoms.push(("C", carbon));
                    bonds.push((0, at, 1));
                    // Stagger each methyl's three H atoms about its own C–C bond.
                    let u = [radial, -x * cos, -x * sin];
                    let v = [0., -sin, cos];
                    for h in 0..3 {
                        let phi = f64::from(h) * std::f64::consts::TAU / 3.;
                        let spoke = add3(scale3(u, phi.cos()), scale3(v, phi.sin()));
                        let dir = add3(scale3(axis, 1. / 3.), scale3(spoke, 8_f64.sqrt() / 3.));
                        bonds.push((at, atoms.len(), 1));
                        atoms.push(("H", add3(carbon, scale3(dir, 1.09))));
                    }
                }
                (atoms, bonds)
            }
            FragmentKind::Vinyl => (
                vec![
                    ("C", [bond_len, 0., 0.]),
                    ("C", [bond_len + 0.67, 1.16, 0.]),
                    ("H", [bond_len + 0.54, -0.94, 0.]),
                    ("H", [bond_len + 1.75, 1.16, 0.]),
                    ("H", [bond_len + 0.13, 2.10, 0.]),
                ],
                vec![(0, 1, 2), (0, 2, 1), (1, 3, 1), (1, 4, 1)],
            ),
            FragmentKind::Ethynyl => (
                vec![
                    ("C", [bond_len, 0., 0.]),
                    ("C", [bond_len + 1.20, 0., 0.]),
                    ("H", [bond_len + 2.26, 0., 0.]),
                ],
                vec![(0, 1, 3), (1, 2, 1)],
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
                    // The attached ring uses the ferrocene preset's five-contact graph.
                    let order = if parent_idx.is_some() { 1 } else { 4 };
                    bonds.push((k, (k + 1) % 5, order));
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
            FragmentKind::Bipy => {
                // Two cis pyridyl rings joined at their 2 positions. The
                // attachment axis bisects the two metal–nitrogen contacts.
                let mut atoms = Vec::with_capacity(20);
                let mut bonds = vec![(5, 11, 1)];
                let site = |side: f64, k: usize, radius: f64| {
                    let angle = (210. - k as f64 * 60.).to_radians();
                    [
                        bond_len + 1.18 + radius * angle.cos(),
                        side * (2.1 + radius * angle.sin()),
                        0.,
                    ]
                };
                for (start, side) in [(0, 1.), (6, -1.)] {
                    for k in 0..6 {
                        atoms.push((if k == 0 { "N" } else { "C" }, site(side, k, 1.36)));
                        bonds.push((
                            start + k,
                            start + (k + 1) % 6,
                            if k % 2 == 0 { 2 } else { 1 },
                        ));
                    }
                }
                for (start, side) in [(0, 1.), (6, -1.)] {
                    for k in 1..=4 {
                        bonds.push((start + k, atoms.len(), 1));
                        atoms.push(("H", site(side, k, 2.44)));
                    }
                }
                (atoms, bonds)
            }
        };

        // Re-root the fragment when the user selected a non-default attachment site.
        let custom_site = attach_site.filter(|&s| {
            s < atoms.len() && (s != 0 || matches!(kind, FragmentKind::Cp | FragmentKind::Bipy))
        });
        let neutral_ligand = matches!(
            kind,
            FragmentKind::Carbonyl
                | FragmentKind::Water
                | FragmentKind::Ammonia
                | FragmentKind::Cp
                | FragmentKind::PMe3
                | FragmentKind::Bipy
        );
        if let Some(site_idx) = custom_site
            && let Some(&(_, site_pos)) = atoms.get(site_idx)
        {
            // 1. Cap the default open site (atom 0) on ordinary substituents so its valence stays full.
            if !neutral_ligand && let Some(&(root_el, root_pos)) = atoms.first() {
                let h_len = Self::ideal_attach_distance(root_el, "H", 1);
                bonds.push((0, atoms.len(), 1));
                atoms.push(("H", [root_pos[0] - h_len, root_pos[1], root_pos[2]]));
            }
            // 2. Find an H bonded to `site_idx` to remove, or use the outward lone-pair direction.
            let bonded_h = bonds.iter().find_map(|&(a, b, _)| {
                if a == site_idx && atoms.get(b).is_some_and(|x| x.0 == "H") {
                    Some(b)
                } else if b == site_idx && atoms.get(a).is_some_and(|x| x.0 == "H") {
                    Some(a)
                } else {
                    None
                }
            });
            let out_dir = if let Some(h_idx) = bonded_h
                && let Some(&(_, h_pos)) = atoms.get(h_idx)
            {
                let d = sub3(h_pos, site_pos);
                scale3(d, 1.0 / len3(d).max(1e-6))
            } else {
                // Lone-pair donor (e.g. CO at O, or Bipy κ¹-N): point away from bonded neighbors.
                let mut nb_sum = [0.0; 3];
                for &(a, b, _) in &bonds {
                    let other = if a == site_idx {
                        Some(b)
                    } else if b == site_idx {
                        Some(a)
                    } else {
                        None
                    };
                    if let Some(nb) = other
                        && let Some(&(_, p_nb)) = atoms.get(nb)
                    {
                        let d = sub3(p_nb, site_pos);
                        let l = len3(d);
                        if l > 1e-6 {
                            nb_sum = add3(nb_sum, scale3(d, 1.0 / l));
                        }
                    }
                }
                let l = len3(nb_sum);
                if l > 1e-6 {
                    scale3(nb_sum, -1.0 / l)
                } else {
                    [-1.0, 0.0, 0.0]
                }
            };
            // Remove the replaced H (if any) and remap indices.
            let mut new_site = site_idx;
            if let Some(h_idx) = bonded_h {
                atoms.remove(h_idx);
                bonds.retain(|&(a, b, _)| a != h_idx && b != h_idx);
                for (a, b, _) in &mut bonds {
                    if *a > h_idx {
                        *a -= 1;
                    }
                    if *b > h_idx {
                        *b -= 1;
                    }
                }
                if new_site > h_idx {
                    new_site -= 1;
                }
            }
            // Keep Cp ring aromatic in η¹ mode so double/aromatic bonds read cleanly.
            if kind == FragmentKind::Cp {
                for (a, b, ord) in &mut bonds {
                    if *a < 5 && *b < 5 {
                        *ord = 4;
                    }
                }
            }
            // 3. Rigidly align `-out_dir` -> `+X` and move `site_pos` -> `[bond_len, 0, 0]`,
            //    preserving planar fragments in the local XY plane.
            let ex = scale3(out_dir, -1.0);
            let z_ref = if ex[2].abs() < 0.9 {
                [0.0, 0.0, 1.0]
            } else {
                [0.0, 1.0, 0.0]
            };
            let ey_raw = cross3(z_ref, ex);
            let ey = scale3(ey_raw, 1.0 / len3(ey_raw).max(1e-6));
            let ez = cross3(ex, ey);
            for (_, p) in &mut atoms {
                let rel = sub3(*p, site_pos);
                *p = [bond_len + dot3(rel, ex), dot3(rel, ey), dot3(rel, ez)];
            }
            // 4. Swap `new_site` into slot 0 so `atoms[0]` is always the attachment root.
            if new_site != 0 {
                atoms.swap(0, new_site);
                for (a, b, _) in &mut bonds {
                    if *a == 0 {
                        *a = new_site;
                    } else if *a == new_site {
                        *a = 0;
                    }
                    if *b == 0 {
                        *b = new_site;
                    } else if *b == new_site {
                        *b = 0;
                    }
                }
            }
        }

        // Cap the open attachment site of a free substituent with hydrogen.
        if parent_idx.is_none()
            && (!neutral_ligand
                || (custom_site.is_some()
                    && !matches!(kind, FragmentKind::Carbonyl)
                    && !(kind == FragmentKind::Bipy && matches!(custom_site, Some(0 | 6)))))
            && let Some(&(root, _)) = atoms.first()
        {
            let h_len = Self::ideal_attach_distance(root, "H", 1);
            bonds.push((0, atoms.len(), 1));
            atoms.push(("H", [-h_len, 0., 0.]));
        }
        if removed.len() == 4
            && let Some(parent) = parent_idx
        {
            let moving = atoms
                .iter()
                .filter(|(_, p)| p[1] != 0. || p[2] != 0.)
                .map(|(sym, p)| (*p, f64::from(element_info(sym).2)))
                .collect::<Vec<_>>();
            let rotate = |[x, y, z]: [f64; 3], angle: f64| {
                let (s, c) = angle.sin_cos();
                [x, c * y - s * z, s * y + c * z]
            };
            let turn = self.attachment_turn(parent, &removed, base_pos, &moving, |p, angle| {
                to_world(rotate(p, angle))
            });
            if turn != 0. {
                for (_, p) in &mut atoms {
                    *p = rotate(*p, turn);
                }
            }
        }
        for (_, pos) in &mut atoms {
            *pos = to_world(*pos);
        }
        FragmentPlan {
            atoms,
            bonds,
            contacts: match kind {
                _ if parent_idx.is_none() => &[],
                _ if custom_site.is_some() => &[0],
                FragmentKind::Cp => &[0, 1, 2, 3, 4],
                FragmentKind::Bipy => &[0, 6],
                _ => &[0],
            },
            parent_pos: base_pos,
            center: to_world([bond_len, 0., 0.]),
            parent_idx,
            parent_image,
            removed,
        }
    }

    /// Turn a substituent about the attachment bond only if its initial
    /// orientation clashes. Moving sites are offsets from the pivot paired
    /// with van der Waals radii. The caller supplies their rotated world positions.
    pub(super) fn attachment_turn(
        &self,
        parent: usize,
        removed: &[usize],
        pivot: [f64; 3],
        moving: &[([f64; 3], f64)],
        at_angle: impl Fn([f64; 3], f64) -> [f64; 3],
    ) -> f64 {
        const CLEARANCE: f64 = 0.65;
        if moving.is_empty() {
            return 0.;
        }
        let image = reshiki::materials3d::minimum_image_search(self.cell.map(|c| c.vectors));
        let reach = moving
            .iter()
            .map(|(p, r)| len3(*p) + CLEARANCE * r)
            .fold(0., f64::max);
        let nearby = self
            .atoms
            .iter()
            .enumerate()
            .filter_map(|(i, atom)| {
                if i == parent || removed.contains(&i) {
                    return None;
                }
                let radius = f64::from(element_info(&atom.element).2);
                let d = image(sub3(atom.xyz, pivot));
                (len3(d) <= reach + CLEARANCE * radius).then_some((atom.xyz, radius))
            })
            .collect::<Vec<_>>();
        // A copied group can be half of a large molecule. Bound the preview
        // search to the cost of a small template against a full Studio frame.
        // Keep the aligned pose if we cannot score every relevant contact.
        const MAX_PAIRS: usize = 20 * super::MAX_STUDIO_ATOMS;
        if nearby.is_empty() || moving.len() * nearby.len() > MAX_PAIRS {
            return 0.;
        }
        let mut best = 0.;
        let mut turn = 0.;
        'angles: for step in [0, 1, -1, 2, -2, 3, -3, 4, -4, 5, -5, 6] {
            let angle = f64::from(step) * std::f64::consts::FRAC_PI_6;
            let mut score = CLEARANCE * CLEARANCE;
            for &(p, r) in moving {
                let xyz = at_angle(p, angle);
                for &(q, rq) in &nearby {
                    let d = image(sub3(xyz, q));
                    score = score.min(dot3(d, d) / (r + rq).powi(2));
                    if score <= best {
                        continue 'angles;
                    }
                }
            }
            best = score;
            turn = angle;
            if score >= CLEARANCE * CLEARANCE {
                break;
            }
        }
        turn
    }

    #[cfg(test)]
    pub(in super::super) fn attach_fragment_at(
        &mut self,
        anchor_idx: Option<usize>,
        free_pos: [f64; 3],
        kind: FragmentKind,
    ) -> (usize, bool) {
        self.attach_fragment_with_site(anchor_idx, free_pos, kind, None)
    }

    pub(in super::super) fn attach_fragment_with_site(
        &mut self,
        anchor_idx: Option<usize>,
        free_pos: [f64; 3],
        kind: FragmentKind,
        attach_site: Option<usize>,
    ) -> (usize, bool) {
        let plan = self.fragment_plan_with_site(anchor_idx, kind, attach_site);
        // A substituted methyl is the same attachment site in the drawing.
        // Keep its ID and layout even when the new root is a different element.
        let source = match plan.removed.as_slice() {
            [carbon, _, _, _] => self.atoms.get(*carbon).and_then(|a| a.source),
            _ => None,
        };
        self.delete_atoms(&plan.removed);
        let parent_idx = plan
            .parent_idx
            .map(|i| i - plan.removed.iter().filter(|&&r| r < i).count());
        let base_idx = self.atoms.len();
        for (sym, pos) in plan.atoms {
            let xyz = if parent_idx.is_some() {
                pos
            } else {
                add3(free_pos, pos)
            };
            self.add_atom(sym, xyz, None);
        }
        if let Some(root) = self.atoms.get_mut(base_idx) {
            root.source = source;
        }
        // Sites are built together in one unwrapped coordinate frame.
        for (a, b, order) in plan.bonds {
            self.bonds
                .push(Bond3::normalized(base_idx + a, base_idx + b, order));
        }
        if kind == FragmentKind::Nitro
            && let [n, _, o, ..] = self.atoms.get_mut(base_idx..).unwrap_or_default()
        {
            n.charge = 1;
            o.charge = -1;
        }
        if let Some(parent) = parent_idx {
            // A replacement stays in the selected H's image. Only the links
            // back to the parent can cross a cell boundary.
            for &offset in plan.contacts {
                let site = base_idx + offset;
                let dative = kind == FragmentKind::Bipy
                    && (attach_site.is_none() || matches!(attach_site, Some(0 | 6)));
                let (a, b, image, order) = if dative {
                    (site, parent, plan.parent_image, reshiki::bonds::DATIVE)
                } else {
                    (parent, site, plan.parent_image.map(|n| -n), 1)
                };
                if image != [0; 3] {
                    self.crossings
                        .get_or_insert_default()
                        .push(ImageBond { a, b, image, order });
                } else {
                    self.bonds.push(Bond3::normalized(a, b, order));
                }
            }
        }
        let mut overlap = false;
        if let Some(parent) = parent_idx
            && self
                .atoms
                .get(parent)
                .is_some_and(|a| is_metal_element(&a.element))
        {
            let image = reshiki::materials3d::minimum_image_search(self.cell.map(|c| c.vectors));
            let (existing, added) = self.atoms.split_at(base_idx);
            overlap = added.iter().any(|a| {
                let radius = element_info(&a.element).1;
                existing.iter().enumerate().any(|(i, b)| {
                    i != parent
                        && len3(image(sub3(a.xyz, b.xyz)))
                            < 0.72 * f64::from(radius + element_info(&b.element).1)
                })
            });
        }
        (base_idx, overlap)
    }

    pub(in super::super) fn add_hydrogens(&mut self) -> usize {
        let orig_len = self.atoms.len();
        for i in 0..orig_len {
            let Some(atom) = self.atoms.get(i) else {
                continue;
            };
            if !matches!(
                atom.element.as_str(),
                "C" | "Si" | "N" | "P" | "O" | "S" | "B"
            ) {
                continue;
            }
            if let Some(target) = atom.hydrogen_valence() {
                self.append_hydrogens(i, (target - self.bond_order_sum(i)).max(0) as usize, None);
            }
        }
        self.atoms.len() - orig_len
    }

    pub(super) fn append_hydrogens(
        &mut self,
        parent: usize,
        count: usize,
        mut drawing_neighbors: Option<&mut Vec<BondedNeighbor>>,
    ) {
        let Some(atom) = self.atoms.get(parent) else {
            return;
        };
        let origin = atom.xyz;
        let bond_len = match atom.element.as_str() {
            "O" => 0.97,
            "N" => 1.01,
            "S" => 1.34,
            "Si" => 1.48,
            "C" | "P" | "B" => 1.09,
            sym => Self::ideal_attach_distance(sym, "H", 1),
        };
        // Each new H participates in the next direction, as with repeated +H.
        for _ in 0..count {
            let dir = match &drawing_neighbors {
                Some(neighbors) => self.open_direction(parent, neighbors),
                None => self.best_open_valence_dir(parent),
            };
            let pos = add3(origin, scale3(dir, bond_len));
            let index = self.add_atom("H", pos, Some(parent));
            if let Some(neighbors) = &mut drawing_neighbors {
                neighbors.push(BondedNeighbor::direct(index, sub3(pos, origin), 1, false));
            }
        }
    }

    pub(in super::super) fn remove_hydrogens(&mut self) -> usize {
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
}
