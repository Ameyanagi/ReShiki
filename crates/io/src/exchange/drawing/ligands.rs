//! Hidden-charge and aromatic-ligand presentation using native CDX symbols.
use super::*;
use crate::document::Atom;

/// Bracketed ions, aromatic carbons and coordination sites use invisible
/// symbols referring to their atoms, preserving chemistry and presentation.
/// A reopened ion bracket keeps its net charge as grouped text.
pub(super) fn hidden_charges(doc: &Document) -> HashSet<u64> {
    let hidden: HashMap<_, _> = doc
        .atoms
        .iter()
        .filter(|atom| atom.display.hide_charge && atom.charge != 0)
        .map(|atom| (atom.id, atom))
        .collect();
    if hidden.is_empty() {
        return HashSet::new();
    }
    // Use the underlying contacts, independent of whether the drawing
    // groups them into a Cp line or shows separate donor arrows.
    let metals: HashSet<_> = doc
        .atoms
        .iter()
        .filter(|atom| crate::joining::coordination_metal(atom))
        .map(|atom| atom.id)
        .collect();
    let coordinated: HashSet<_> = doc
        .bonds
        .iter()
        .filter(|b| b.is_dative() && metals.contains(&b.b))
        .flat_map(|b| [b.a, b.b])
        .collect();
    // Detached rings can retain aromatic bonds alone.
    let aromatic: HashSet<_> = doc
        .bonds
        .iter()
        .filter(|b| b.order == 4)
        .flat_map(|b| [b.a, b.b])
        .collect();
    let mut supported: HashSet<_> = hidden
        .values()
        .filter(|atom| {
            doc.groups.iter().any(|group| {
                group.members.contains(&atom.id)
                    && group.members.iter().any(|id| {
                        doc.annotations.iter().any(|a| a.id == *id)
                            || doc.graphics.iter().any(|g| {
                                g.id == *id && g.kind.brackets() && g.superscript.is_some()
                            })
                    })
            }) || atom.marks.is_empty()
                && (atom.charge.unsigned_abs() == 1
                    && atom.element == "C"
                    && (atom.aromatic || aromatic.contains(&atom.id))
                    || coordinated.contains(&atom.id)
                    || haptic_metal(atom, doc))
        })
        .map(|atom| atom.id)
        .collect();
    // Only the carbon touches the metal in CO and isocyanides. Preserve
    // both hidden signs together, or let clipboard copy show both if an
    // existing mark prevents the invisible charge symbol on either atom.
    for (carbon, end) in crate::engine::carbon_donor_charge_pairs(doc) {
        if hidden.contains_key(&carbon)
            && let Some(partner) = hidden.get(&end)
        {
            if supported.contains(&carbon) && (partner.marks.is_empty() || supported.contains(&end))
            {
                supported.insert(end);
            } else {
                supported.remove(&carbon);
                supported.remove(&end);
            }
        }
    }
    supported
}

fn haptic_metal(atom: &Atom, doc: &Document) -> bool {
    doc.bonds.iter().any(|b| {
        let other = if b.a == atom.id {
            b.b
        } else if b.b == atom.id {
            b.a
        } else {
            return false;
        };
        doc.atom(other)
            .is_some_and(|a| a.attachment == Some(crate::attachments::Kind::MultiCenter))
    })
}

// Explicit NumHydrogens forces an atom label in external readers. These
// ordinary aromatic CH vertices already carry their H through the ring bonds.
pub(super) fn implicit_carbon(atom: &Atom, doc: &Document) -> bool {
    if atom.element != "C"
        || !atom.aromatic
        || atom.explicit_h != 1
        || atom.isotope != 0
        || atom.radical_electrons != 0
        || !atom.marks.is_empty()
    {
        return false;
    }
    let bonds: Vec<_> = doc
        .bonds
        .iter()
        .filter(|b| b.a == atom.id || b.b == atom.id)
        .collect();
    bonds.len() == 2 && bonds.iter().all(|b| b.order == 4)
}

impl Writer<'_> {
    pub(super) fn hidden_charges(&mut self, hidden: &HashSet<u64>) -> Result<()> {
        for atom in self.doc.atoms.iter().filter(|a| hidden.contains(&a.id)) {
            // Native symbol association depends on proximity as well as the
            // explicit owner reference. Keep the invisible mark beside its atom.
            let unit = real(self.doc.drawing_style.font_size_pt) / self.scale;
            let p = P::from(atom.position);
            let ring = self
                .doc
                .atoms
                .iter()
                .find(|a| a.centroid.contains(&atom.id));
            let away = ring.map(|ring| {
                self.doc
                    .bonds
                    .iter()
                    .find_map(|bond| {
                        let other = if bond.a == ring.id {
                            bond.b
                        } else if bond.b == ring.id {
                            bond.a
                        } else {
                            return None;
                        };
                        self.doc
                            .atom(other)
                            .filter(|a| !ring.centroid.contains(&a.id))
                            .map(|a| a.position)
                    })
                    .unwrap_or(ring.position)
            });
            let offset = away
                .map(|origin| {
                    let dx = p.x - real(origin.x);
                    let dy = p.y - real(origin.y);
                    let length = dx.hypot(dy).max(0.001);
                    (dx / length * unit * 0.3, dy / length * unit * 0.3)
                })
                .unwrap_or((0., -unit * 0.3));
            let center = p.add(offset.0, offset.1);
            let id = self.id()?;
            let mark = self.tree.add(
                Some(self.fragment),
                "graphic",
                [
                    ("id", id),
                    ("GraphicType", "Symbol".into()),
                    (
                        "SymbolType",
                        if atom.charge > 0 { "Plus" } else { "Minus" }.into(),
                    ),
                    ("Visible", "no".into()),
                    (
                        "BoundingBox",
                        format!(
                            "{} {}",
                            self.position(center.add(unit * 0.25, 0.)),
                            self.position(center.add(-unit * 0.25, 0.))
                        ),
                    ),
                ],
            )?;
            self.tree.add(
                Some(mark),
                "represent",
                [
                    ("attribute", "Charge".into()),
                    ("object", self.atom_xml(atom.id)?),
                ],
            )?;
        }
        Ok(())
    }

    pub(super) fn projected_circle(
        &mut self,
        circle: &crate::aromatic::Circle,
        atom: u64,
    ) -> Result<()> {
        for (points, closed) in super::objects::curve_points(&circle.graphic().commands())? {
            let artwork = self.curve(
                self.fragment,
                &points,
                closed,
                circle.color,
                false,
                real(circle.width_pt),
                false,
                1,
            )?;
            self.atom_artwork.insert(artwork, atom);
        }
        Ok(())
    }
}
