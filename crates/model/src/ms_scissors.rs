//! Homolytic bond cuts for the MS Scissors preview. Only the intact parent
//! goes through chemical preparation. A cut never fills an open valence with H.
use crate::{
    chemistry::{self, AtomFacts},
    document::Document,
};
use std::collections::{HashMap, HashSet, hash_map::Entry};

#[derive(Debug, Clone)]
pub struct Molecule {
    ids: Vec<u64>,
    atoms: Vec<AtomFacts>,
    neighbors: HashMap<u64, Vec<(u64, u8)>>,
    notice: Option<&'static str>,
}

#[derive(Debug, Clone, Default)]
pub struct Fragment {
    pub ids: Vec<u64>,
    /// Unicode formula including isotope labels and charge. Radicals are separate.
    pub formula: String,
    /// Exact mass in Da, including the electron correction for the formal charge.
    pub exact_mass: f64,
    pub radicals: u32,
    pub charge: i32,
    /// In the same order as `ids`, with the original attached hydrogen counts.
    pub atoms: Vec<AtomFacts>,
}

/// An unavailable isotope pattern can still leave a valid exact mass. Reject
/// missing masses before displaying either a whole molecule or a cut.
pub fn validate_mass_atoms(parent: &Document) -> Result<(), String> {
    if parent.atoms.iter().any(|atom| !atom.purpose.is_chemical()) {
        return Err("Choose a Chemistry or Reference molecule.".into());
    }
    validate_mass_elements(parent)
}

/// The inspector also accepts explicitly selected illustration atoms.
pub fn validate_mass_elements(parent: &Document) -> Result<(), String> {
    for atom in &parent.atoms {
        if atom.element == "*" {
            return Err("An exact mass requires an element at every atom".into());
        }
        if atom.isotope != 0 && !chemistry::isotopes::is_known_nuclide(&atom.element, atom.isotope)
        {
            return Err(format!(
                "No exact mass for {}{}",
                atom.isotope, atom.element
            ));
        }
    }
    Ok(())
}

/// Check the original drawing before extracting a component. A bonded
/// ring centre and its ring belong to separate components in the bond graph.
pub fn validate_mass_contacts(doc: &Document, members: &HashSet<u64>) -> Result<(), String> {
    if doc.atoms.iter().any(|a| {
        !a.centroid.is_empty()
            && (members.contains(&a.id) || a.centroid.iter().any(|id| members.contains(id)))
            && doc.bonds.iter().any(|b| b.a == a.id || b.b == a.id)
    }) {
        return Err("Mass previews require explicit bonds instead of ring-centre contacts.".into());
    }
    Ok(())
}

/// Capture one complete molecule in drawing order before the cut line moves.
pub fn prepare(doc: &Document, atom_id: u64) -> Result<Molecule, String> {
    let ids = crate::molecule_names::component(doc, atom_id);
    if ids.is_empty() {
        return Err("Choose an atom in a molecule".into());
    }
    if crate::generic::intersects(doc, &ids) {
        return Err(crate::generic::NOTICE.into());
    }
    if crate::models3d::crystal::touches(doc, &ids) {
        return Err(chemistry::document::Error::DistanceBonds.to_string());
    }
    let members: HashSet<_> = ids.iter().copied().collect();
    validate_mass_contacts(doc, &members)?;
    let mut parent = Document {
        version: doc.version,
        atoms: doc
            .atoms
            .iter()
            .filter(|a| members.contains(&a.id))
            .cloned()
            .collect(),
        bonds: doc
            .bonds
            .iter()
            .filter(|b| members.contains(&b.a) || members.contains(&b.b))
            .cloned()
            .collect(),
        ..Document::default()
    };
    crate::atom_labels::clear_computed(&mut parent);
    validate_mass_atoms(&parent)?;
    let mut prepared = chemistry::document::prepare(&parent).map_err(|e| e.to_string())?;
    let atoms = prepared.state.graph.atom_facts()?;

    // Freeze the drawn alternating bonds *before* assigning any remaining
    // aromatic circles. Even at a fused junction the solver must account for
    // pi bonds already present. Nonaromatic groups keep their normalized orders.
    for (drawn, bond) in parent.bonds.iter().zip(&mut prepared.state.graph.bonds) {
        if bond.aromatic && matches!(drawn.order, 1 | 2) {
            bond.order = drawn.order;
            bond.aromatic = false;
        }
    }
    let circles = prepared.state.graph.bonds.iter().any(|b| b.order == 4);
    let graph = if circles {
        chemistry::document::kekule(&prepared)
            .map_err(|e| e.to_string())?
            .assignment
            .graph
    } else {
        prepared.state.graph
    };
    let mut normalized = parent
        .atoms
        .iter()
        .zip(&atoms)
        .any(|(drawn, fact)| drawn.charge != i32::from(fact.charge));
    let mut neighbors = HashMap::<_, Vec<_>>::new();
    for (drawn, bond) in parent.bonds.iter().zip(&graph.bonds) {
        let order = bond.order;
        if !matches!(order, 1..=3 | 6) {
            return Err("MS Scissors requires covalent bonds of known order".into());
        }
        normalized |= drawn.order != 4 && drawn.order != order;
        neighbors.entry(drawn.a).or_default().push((drawn.b, order));
        neighbors.entry(drawn.b).or_default().push((drawn.a, order));
    }
    Ok(Molecule {
        ids,
        atoms,
        neighbors,
        notice: match (normalized, circles) {
            (false, false) => None,
            (true, false) => Some("Using normalized bond orders and charges"),
            (false, true) => Some("Aromatic circles use one Kekulé form"),
            (true, true) => Some(
                "Using normalized bond orders and charges. Aromatic circles use one Kekulé form",
            ),
        },
    })
}

fn pair(a: u64, b: u64) -> (u64, u64) {
    (a.min(b), a.max(b))
}

impl Molecule {
    pub fn ids(&self) -> &[u64] {
        &self.ids
    }

    /// Which chemical assignments differ from the original canvas drawing.
    pub fn notice(&self) -> Option<&'static str> {
        self.notice
    }

    /// Undirected cuts are a set. Each severed electron pair leaves one
    /// electron at each end, even if another path still joins the two ends.
    pub fn fragments(&self, cuts: &[(u64, u64)]) -> Result<Vec<Fragment>, String> {
        let cuts: HashSet<_> = cuts.iter().map(|&(a, b)| pair(a, b)).collect();
        let mut found = 0;
        let mut membership = HashMap::with_capacity(self.ids.len());
        let mut fragments = Vec::new();
        for &seed in &self.ids {
            if membership.contains_key(&seed) {
                continue;
            }
            let mut pending = vec![seed];
            while let Some(id) = pending.pop() {
                let Entry::Vacant(slot) = membership.entry(id) else {
                    continue;
                };
                let mut extra = 0u32;
                for &(other, order) in self.neighbors.get(&id).into_iter().flatten() {
                    if cuts.contains(&pair(id, other)) {
                        found += usize::from(id < other);
                        extra += crate::bonds::valence_units(order, false) / 2;
                    } else {
                        pending.push(other);
                    }
                }
                slot.insert((fragments.len(), extra));
            }
            fragments.push(Fragment::default());
        }
        if found != cuts.len() {
            return Err("The cut includes a bond outside this molecule".into());
        }

        // Keep both fragments and their atoms in stable drawing order.
        for (&id, mut atom) in self.ids.iter().zip(self.atoms.iter().copied()) {
            let &(index, extra) = membership.get(&id).ok_or("Missing fragment membership")?;
            let fragment = fragments.get_mut(index).ok_or("Missing fragment")?;
            atom.radical_electrons = u8::try_from(u32::from(atom.radical_electrons) + extra)
                .map_err(|_| "Too many radical electrons on one atom")?;
            fragment.charge += i32::from(atom.charge);
            fragment.ids.push(id);
            fragment.atoms.push(atom);
        }
        for fragment in &mut fragments {
            let values = chemistry::properties(&fragment.atoms)?;
            fragment.exact_mass = values.exact_mass;
            fragment.radicals = values.unpaired_electrons;
            // The properties panel writes charged radicals as [formula]•⁺.
            fragment.formula = match values
                .display_formula
                .strip_prefix('[')
                .and_then(|s| s.split_once("]•"))
            {
                Some((formula, charge)) => format!("{formula}{charge}"),
                None => values.display_formula,
            };
        }
        Ok(fragments)
    }
}

#[cfg(test)]
mod tests;
