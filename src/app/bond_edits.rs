//! Bond drawing settings and edits to selected bonds.
use super::App;
use crate::canvas::Tool;
use reshiki::bonds::BondPreset;
use reshiki::scene::{complete_ring_lines, contact_starts, restyle_ring_contact, ring_contacts};
use std::collections::HashSet;

impl App {
    pub(super) fn make_ionic(&mut self) {
        let before = self.tab.doc.clone();
        match reshiki::ionic::make_ionic(&mut self.tab.doc, &self.tab.selected) {
            Ok(_) => self.changed(before),
            Err(error) => {
                self.status = error;
                self.error = true;
            }
        }
    }

    pub(super) fn center_ring_charge(&mut self) {
        let before = self.tab.doc.clone();
        match reshiki::aromatic::toggle_center_charge(&mut self.tab.doc, &self.tab.selected) {
            Ok(_) => self.changed(before),
            Err(error) => {
                self.status = error;
                self.error = true;
            }
        }
    }

    pub(super) fn reset_bond_drawing(&mut self) {
        self.tab.bond_drawing = Default::default();
        self.tab.bond_drawing.length = self.tab.doc.drawing_style.bond_length_world;
        self.tab.drawing_length_input = self.tab.doc.drawing_style.bond_length_pt.to_string();
        self.tab.chain_drawing.angle = 120.;
        self.tab.chain_angle_input = "120".into();
        self.status = format!(
            "{} bond defaults · {} pt length · 120° chain angle",
            self.tab.doc.drawing_style.name, self.tab.doc.drawing_style.bond_length_pt
        );
        self.error = false;
    }
    pub(super) fn set_drawing_length(&mut self, value: String) {
        self.tab.drawing_length_input = value;
        if let Ok(points) = self.tab.drawing_length_input.parse::<f32>()
            && points.is_finite()
            && (1.0..=300.0).contains(&points)
        {
            self.tab.bond_drawing.length = reshiki::style::DEFAULT.world(points);
            self.error = false;
        } else {
            self.status = "Bond length must be between 1 and 300 pt".into();
            self.error = true;
        }
    }
    pub(super) fn set_chain_atoms(&mut self, value: String) {
        self.tab.chain_atoms_input = value;
        if self.tab.chain_atoms_input.is_empty() {
            self.tab.chain_drawing.atoms = None;
            self.error = false;
        } else if let Ok(count) = self.tab.chain_atoms_input.parse::<usize>()
            && (1..=reshiki::chains::MAX_ATOMS).contains(&count)
        {
            self.tab.chain_drawing.atoms = Some(count);
            self.error = false;
        } else {
            self.status = "Enter 1–512 chain atoms, or clear for automatic length".into();
            self.error = true;
        }
    }
    pub(super) fn set_chain_angle(&mut self, value: String) {
        self.tab.chain_angle_input = value;
        if let Ok(angle) = self.tab.chain_angle_input.parse::<f32>()
            && angle.is_finite()
            && (1.0..=179.0).contains(&angle)
        {
            self.tab.chain_drawing.angle = angle;
            self.error = false;
        } else {
            self.status = "Chain angle must be between 1° and 179°".into();
            self.error = true;
        }
    }
    /// The bonds between selected atoms. A picked centroid line is all its contacts.
    pub(super) fn selected_bonds(&self) -> HashSet<usize> {
        let doc = &self.tab.doc;
        let selected: HashSet<_> = self.tab.selected.iter().copied().collect();
        let mut picked = doc
            .bonds
            .iter()
            .enumerate()
            .filter(|(_, b)| selected.contains(&b.a) && selected.contains(&b.b))
            .map(|(index, _)| index)
            .collect();
        complete_ring_lines(doc, &mut picked);
        picked
    }
    fn explain_ring_line(&mut self, contacts: usize) {
        let which = match contacts {
            2 => "both",
            3 => "all three",
            4 => "all four",
            5 => "all five",
            6 => "all six",
            n => &format!("all {n}"),
        };
        self.status = format!("Use solid or dashed Coordination for {which} contacts");
        self.error = false;
    }
    /// Restyles the line that stands for a π ligand's grouped contacts with its
    /// metal and picks it, so Delete removes the line and not its end atoms.
    /// False when the bond is not such a line.
    pub(super) fn style_ring_line(&mut self, a: u64, b: u64, preset: BondPreset) -> bool {
        let Some(contacts) = ring_contacts(&self.tab.doc, a, b) else {
            return false;
        };
        let before = self.tab.doc.clone();
        self.tab.selected = vec![a, b];
        self.tab.selected_bond = Some(((a, b), self.tab.file_epoch));
        self.tab
            .key_object
            .refresh(&self.tab.doc, &self.tab.selected);
        let mut styled = true;
        for &index in &contacts {
            if let Some(bond) = self.tab.doc.bonds.get_mut(index) {
                styled &= restyle_ring_contact(bond, preset);
            }
        }
        if styled {
            self.changed(before);
        } else {
            self.explain_ring_line(contacts.len());
        }
        true
    }
    pub(super) fn set_bond_dative(&mut self, enabled: bool) {
        let [a, b] = self.tab.selected.as_slice() else {
            return;
        };
        if let Some(contacts) = ring_contacts(&self.tab.doc, *a, *b) {
            return self.explain_ring_line(contacts.len());
        }
        let before = self.tab.doc.clone();
        if self.tab.doc.set_dative(*a, *b, enabled) {
            if enabled
                && self.appearance.dative_arrows
                && let Some(bond) = self.tab.doc.bonds.iter_mut().find(|o| o.connects(*a, *b))
                && bond.display == "solid"
            {
                bond.display = "plain".into();
            }
            self.changed(before);
        }
    }
    pub(super) fn apply_bond_preset(&mut self, preset: BondPreset) {
        let picked = self.tab.selected_bond;
        if let [a, b] = *self.tab.selected.as_slice()
            && self.style_ring_line(a, b, preset)
        {
            // Two selected atoms stay a selection of atoms.
            self.tab.selected_bond = picked;
            return;
        }
        let lines = contact_starts(&self.tab.doc);
        let picked = self.selected_bonds();
        if preset == reshiki::bonds::BondPreset::SolidDative {
            let before = self.tab.doc.clone();
            for (index, bond) in before.bonds.iter().enumerate() {
                if let Some(contact) = self
                    .tab
                    .doc
                    .bonds
                    .get_mut(index)
                    .filter(|b| lines.contains_key(&index) && b.connects(bond.a, bond.b))
                {
                    if picked.contains(&index) {
                        restyle_ring_contact(contact, preset);
                    }
                } else if picked.contains(&index) {
                    preset.place(&mut self.tab.doc, bond.a, bond.b);
                }
            }
            self.changed(before);
            return;
        }
        if preset == reshiki::bonds::BondPreset::Dotted
            && self.tab.doc.bonds.iter().any(|b| {
                self.tab.selected.contains(&b.a)
                    && self.tab.selected.contains(&b.b)
                    && !reshiki::bonds::hydrogen_endpoints(&self.tab.doc, b.a, b.b)
            })
        {
            self.status = "Hydrogen bonds need a bonded explicit H and an acceptor".into();
            self.error = true;
            return;
        }
        let before = self.tab.doc.clone();
        let affected: Vec<_> = self
            .tab
            .doc
            .bonds
            .iter()
            .enumerate()
            .filter(|(index, bond)| {
                picked.contains(index)
                    && !lines.contains_key(index)
                    && !preset.preserves_chemistry(bond)
            })
            .flat_map(|(_, bond)| [bond.a, bond.b])
            .collect();
        self.tab.doc.invalidate_chemistry(&affected);
        for (index, bond) in self.tab.doc.bonds.iter_mut().enumerate() {
            if picked.contains(&index) {
                if lines.contains_key(&index) {
                    restyle_ring_contact(bond, preset);
                } else {
                    preset.apply(bond);
                }
            }
        }
        self.changed(before);
    }
    pub(super) fn set_double_position(&mut self, position: reshiki::bonds::DoublePosition) {
        let before = self.tab.doc.clone();
        for bond in &mut self.tab.doc.bonds {
            if [2, 7].contains(&bond.order)
                && self.tab.selected.contains(&bond.a)
                && self.tab.selected.contains(&bond.b)
            {
                bond.double_position = position;
            }
        }
        self.changed(before);
    }
    pub(super) fn apply_bond_color(&mut self) {
        if let Some(rgb) = super::graphics::parse_color(&self.tab.bond_color_input) {
            self.set_bond_color(reshiki::palette::Color::Custom(rgb));
        } else {
            self.error = true;
            self.status = "Enter a six-digit bond color, such as #205091".into();
        }
    }
    /// Color the selected bonds, keeping a color's theme link.
    pub(super) fn set_bond_color(&mut self, color: reshiki::palette::Color) {
        let before = self.tab.doc.clone();
        for index in self.selected_bonds() {
            if let Some(bond) = self.tab.doc.bonds.get_mut(index) {
                bond.color = color;
            }
        }
        self.remember_custom(Some(color), &before);
        self.changed(before);
        self.sync_bonds();
    }
    pub(super) fn set_purpose(&mut self, purpose: reshiki::purpose::Purpose) {
        let before = self.tab.doc.clone();
        if !reshiki::purpose::set(&mut self.tab.doc, &self.tab.selected, purpose) {
            return;
        }
        self.changed(before);
        if !self.error {
            self.status = match purpose {
                reshiki::purpose::Purpose::Chemistry => "Chemistry · takes part in reactions",
                reshiki::purpose::Purpose::Reference => "Reference · never part of a reaction",
                reshiki::purpose::Purpose::Illustration => {
                    "Illustration · ignored by chemistry tools"
                }
            }
            .into();
        }
    }
    pub(super) fn reverse_selected_bonds(&mut self) {
        let before = self.tab.doc.clone();
        // A centroid line always donates to its metal.
        let lines = contact_starts(&before);
        let affected: Vec<_> = self
            .tab
            .doc
            .bonds
            .iter()
            .enumerate()
            .filter(|(index, b)| {
                self.tab.selected.contains(&b.a)
                    && self.tab.selected.contains(&b.b)
                    && !lines.contains_key(index)
                    && !b.is_projected_dative()
            })
            .flat_map(|(_, b)| [b.a, b.b])
            .collect();
        self.tab.doc.invalidate_chemistry(&affected);
        for (index, b) in self.tab.doc.bonds.iter_mut().enumerate() {
            if self.tab.selected.contains(&b.a)
                && self.tab.selected.contains(&b.b)
                && !lines.contains_key(&index)
            {
                b.reverse_drawn();
            }
        }
        self.changed(before);
    }
    pub(super) fn sync_bonds(&mut self) {
        if let Some(b) = self
            .tab
            .doc
            .bonds
            .iter()
            .find(|b| self.tab.selected.contains(&b.a) && self.tab.selected.contains(&b.b))
        {
            self.tab.bond_color_input =
                reshiki::palette::hex(reshiki::palette::Palette::of(&self.tab.doc).rgb(b.color));
        }
    }
    pub(super) fn apply_current_bond_preset(&mut self, a: u64, b: u64) {
        if let Tool::StyledBond(preset) = self.tool
            && let Some(bond) = self
                .tab
                .doc
                .bonds
                .iter_mut()
                .find(|bond| bond.connects(a, b))
        {
            preset.apply(bond);
        }
    }
    pub(super) fn bond_style(&self) -> (u8, &'static str) {
        match self.tool {
            Tool::Bond(n) => (n, "plain"),
            Tool::StyledBond(preset) => {
                let (n, s, _) = preset.parts();
                (n, s)
            }
            Tool::Wedge => (1, "wedge"),
            Tool::Hash => (1, "hash"),
            Tool::Wavy => (1, "wavy"),
            _ => (1, "plain"),
        }
    }
}
