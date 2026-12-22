//! Exact atom/isotope/charge accounting and single-molecule inputs.
use super::{Species, Step, Term, add_term};
use crate::chemistry::{self, document};
use crate::document::{Document, Point};
use crate::reactions::review::HYDROGEN;
use crate::xtb_data::species::{self as composition, calculation, compound_label, molecule_name};
use std::collections::BTreeMap;

type Builtin = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [(usize, usize, u8)],
);

const DIHYDROGEN: Builtin = (HYDROGEN, "hydrogen", &["H", "H"], &[(0, 1, 1)]);

const BUILTINS: &[Builtin] = &[
    ("H₂O", "water", &["O"], &[]),
    ("HCl", "hydrogen chloride", &["Cl"], &[]),
    ("NH₃", "ammonia", &["N"], &[]),
    ("MeOH", "methanol", &["C", "O"], &[(0, 1, 1)]),
    ("HBr", "hydrogen bromide", &["Br"], &[]),
    ("N₂", "nitrogen", &["N", "N"], &[(0, 1, 3)]),
    (
        "CO₂",
        "carbon dioxide",
        &["O", "C", "O"],
        &[(0, 1, 2), (1, 2, 2)],
    ),
    DIHYDROGEN,
];

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Composition {
    atoms: composition::Counts,
    charge: i64,
}

/// Find which copies of level-zero species are represented by the detached
/// complex. Explore only nonnegative atom inventories and charge exact matches.
pub(super) fn occupied_terms(
    species: &[Species],
    terms: impl Iterator<Item = Term>,
    target: &Composition,
) -> Result<Option<Vec<Term>>, String> {
    // Different labels on copies of one species do not change its identity.
    let mut available = Vec::new();
    for term in terms {
        add_term(&mut available, term.species, term.coefficient)?;
    }
    // For each remaining inventory, keep up to two distinct occupancies.
    // They have the same future choices, so two suffice to prove ambiguity.
    let mut states = BTreeMap::from([(target.clone(), vec![Vec::<Term>::new()])]);
    let mut budget = 32_768usize;
    for term in available {
        let part = &species
            .get(term.species)
            .ok_or("Unknown reaction species")?
            .composition;
        let mut next = BTreeMap::<_, Vec<_>>::new();
        for (mut remaining, occupancies) in states {
            for coefficient in 0..=term.coefficient {
                budget = budget
                    .checked_sub(1)
                    .ok_or("Too many ways to match the resting state to the starting inventory")?;
                if coefficient != 0 {
                    remaining.add(part, -1)?;
                    if remaining.atoms.values().any(|&count| count < 0) {
                        break;
                    }
                }
                let matches = next.entry(remaining.clone()).or_default();
                matches.extend(occupancies.iter().take(2 - matches.len()).map(|used| {
                    let mut copies = used.clone();
                    if coefficient != 0 {
                        copies.push(Term {
                            coefficient,
                            ..term
                        });
                    }
                    copies
                }));
                if remaining.is_zero()
                    && let [first, second] = matches.as_slice()
                {
                    let mut left = occupancy_label(species, first, false);
                    let mut right = occupancy_label(species, second, false);
                    if left == right {
                        left = occupancy_label(species, first, true);
                        right = occupancy_label(species, second, true);
                    }
                    return Err(format!(
                        "The resting-state inventory matches both {left} and {right}."
                    ));
                }
            }
        }
        states = next;
    }
    Ok(states
        .remove(&Composition::default())
        .and_then(|mut matches| matches.pop()))
}

fn occupancy_label(species: &[Species], terms: &[Term], distinguish: bool) -> String {
    let mut labels: Vec<_> = terms
        .iter()
        .filter_map(|term| {
            let species = species.get(term.species)?;
            let mut label = species.label.clone();
            if distinguish {
                let identity = species.key.rsplitn(3, '/').last().unwrap_or(&species.key);
                if identity.starts_with("drawn:") {
                    if let Some(atom) = species.atoms.first() {
                        label = format!("{label} at atom {atom}");
                    }
                } else {
                    label = format!("{label} ({identity})");
                }
            }
            Some(if term.coefficient > 1 {
                format!("{} {label}", term.coefficient)
            } else {
                label
            })
        })
        .collect();
    labels.sort_unstable();
    labels.join(" + ")
}

impl Composition {
    fn add(&mut self, other: &Self, coefficient: i64) -> Result<(), String> {
        for (&atom, &count) in &other.atoms {
            let count = count
                .checked_mul(coefficient)
                .ok_or("Atom count overflow")?;
            let entry = self.atoms.entry(atom).or_default();
            *entry = entry.checked_add(count).ok_or("Atom count overflow")?;
        }
        self.atoms.retain(|_, count| *count != 0);
        self.charge = self
            .charge
            .checked_add(
                other
                    .charge
                    .checked_mul(coefficient)
                    .ok_or("Charge overflow")?,
            )
            .ok_or("Charge overflow")?;
        Ok(())
    }

    pub(super) fn is_zero(&self) -> bool {
        self.atoms.is_empty() && self.charge == 0
    }

    pub(super) fn balanced_by(&self, candidate: &Self, product: bool) -> bool {
        let mut corrected = self.clone();
        corrected
            .add(candidate, if product { 1 } else { -1 })
            .is_ok()
            && corrected.is_zero()
    }
}

pub(super) fn difference(species: &[Species], step: &Step) -> Result<Composition, String> {
    let mut difference = Composition::default();
    for (side, sign) in [(&step.reactants, -1), (&step.products, 1)] {
        for term in side {
            let species = species
                .get(term.species)
                .ok_or("Unknown reaction species")?;
            difference.add(&species.composition, i64::from(term.coefficient) * sign)?;
        }
    }
    Ok(difference)
}

pub(super) fn inventory(
    species: &[Species],
    terms: impl Iterator<Item = Term>,
) -> Result<Composition, String> {
    let mut inventory = Composition::default();
    for term in terms {
        let species = species
            .get(term.species)
            .ok_or("Unknown reaction species")?;
        inventory.add(&species.composition, i64::from(term.coefficient))?;
    }
    Ok(inventory)
}

/// Compound numbering is an instance label; the descriptive name remains
/// available separately for the expanded setup and result views.
pub(super) fn labels(doc: &Document, atoms: &[u64], formula: &str) -> (String, String) {
    let number = compound_label(doc, atoms);
    let name = molecule_name(doc, atoms).unwrap_or(formula);
    (number.unwrap_or(name).to_owned(), name.to_owned())
}

pub(super) fn molecule(doc: &Document, atoms: &[u64]) -> Result<Species, String> {
    let calculation = calculation(doc, atoms);
    let prepared = document::prepare(&calculation).map_err(|error| error.to_string())?;
    let first = *atoms.first().ok_or("A reaction species has no atoms")?;
    let (charge, multiplicity) = crate::science::drawn_state(&calculation, first);
    let composition = Composition {
        atoms: composition::prepared_counts(&prepared)?,
        charge: i64::from(charge),
    };
    let protons = composition
        .atoms
        .iter()
        .try_fold(0i64, |sum, (&(number, _), &count)| {
            sum.checked_add(
                i64::from(number)
                    .checked_mul(count)
                    .ok_or("Electron count overflow")?,
            )
            .ok_or("Electron count overflow")
        })?;
    crate::reactions::review::electrons(
        u32::try_from(protons).map_err(|_| "The molecule has too many electrons")?,
        charge,
        multiplicity.saturating_sub(1),
    )?;
    // A SMILES round trip folds ordinary explicitly drawn hydrogens, so O,
    // [H]O[H] and a drawn built-in water are one balancing candidate. Isotopic
    // hydrogens and every supported stereo descriptor remain in the identity.
    let identity = molecular_identity(&prepared.state);
    let key = format!(
        "{}/{charge}/{multiplicity}",
        identity.unwrap_or_else(|| format!(
            "drawn:{atoms:?}:{}",
            crate::science::baseline(&calculation, atoms)
        ))
    );
    let formula = composition::formula(&composition.atoms);
    let (label, name) = labels(doc, atoms, &formula);
    Ok(Species {
        atoms: atoms.to_vec(),
        instances: vec![atoms.to_vec()],
        calculation,
        label,
        name,
        formula,
        charge,
        multiplicity,
        key,
        composition,
        balance_label: None,
    })
}

fn molecular_identity(state: &chemistry::stereo::perception::State) -> Option<String> {
    // Naming intentionally removes explicit unknown stereo. Calculation reuse
    // cannot establish a conformer correspondence across that boundary.
    if crate::molecule_names::unknown_atom_units(state)
        .into_iter()
        .any(|unknown| unknown)
        || state
            .metadata
            .bonds
            .iter()
            .any(|bond| bond.unknown_stereo || bond.stereo == 1)
    {
        return None;
    }
    let written = crate::molecule_names::canonical_traversal(state).ok()?;
    let prepared = chemistry::smiles::prepare_with_order(&written.text).ok();
    let normalized = prepared
        .as_ref()
        // Canonical identity stores M/P axes in reserved atom maps. Decode
        // them before re-encoding, since ordinary maps are otherwise removed.
        .and_then(|(p, _)| crate::molecule_names::apply_axis_markers(&p.state).ok())
        .and_then(|state| crate::molecule_names::canonical_identity(&state).ok());
    // A SMILES reader may clear an invertible amine's tag. Its raw @/@@
    // is in drawing bond order, so compare pyramids in ligand rank order
    // without changing SMILES output or assigning stereo to equivalent arms.
    let mut key = normalized.unwrap_or(written.text);
    let mut amines = state
        .metadata
        .atoms
        .iter()
        .enumerate()
        .filter_map(|(i, atom)| {
            Some((
                i,
                atom.chiral_tag,
                crate::science::drawn_amine_neighbors(state, i)?,
            ))
        })
        .peekable();
    if amines.peek().is_some() {
        // Use the same normalized graph as the identity. It has folded
        // ordinary H, cleaned ligand stereo and only retained M/P axis maps.
        let (prepared, kept) = prepared?;
        let folded = &prepared.state;
        let classes = chemistry::ranking::rank_cached(
            &folded.graph,
            &folded.rings.atoms,
            &folded.metadata,
            chemistry::ranking::Options {
                break_ties: false,
                ..Default::default()
            },
            &folded.valences,
        )
        .ok()?;
        let ranks: BTreeMap<_, _> = kept
            .into_iter()
            .zip(classes)
            .map(|(i, rank)| Some((*written.atom_order.get(i)?, rank)))
            .collect::<Option<_>>()?;
        let mut centers = Vec::new();
        for (i, tag, [a, b, c]) in amines {
            // A folded ordinary hydrogen has no rank and sorts first.
            let (a, b, c) = (ranks.get(&a), ranks.get(&b), ranks.get(&c));
            if a != b && a != c && b != c {
                let ccw = (tag == 2) ^ (a > b) ^ (a > c) ^ (b > c);
                centers.push((*ranks.get(&i)?, ccw));
            }
        }
        centers.sort_unstable();
        for (rank, ccw) in centers {
            key.push_str(&format!(" N{rank}{}", if ccw { "@" } else { "@@" }));
        }
    }
    Some(key)
}

pub(super) fn candidates() -> Result<Vec<Species>, String> {
    let mut candidates = Vec::new();
    for &builtin @ (label, name, ..) in BUILTINS {
        let mut doc = Document::default();
        let ids = add_builtin(&mut doc, builtin)?;
        let mut species = molecule(&doc, &ids)?;
        species.atoms.clear();
        species.instances.clear();
        species.label = name.into();
        species.name = name.into();
        species.balance_label = Some(label.into());
        candidates.push(species);
    }
    Ok(candidates)
}

fn add_builtin(doc: &mut Document, (_, _, elements, bonds): Builtin) -> Result<Vec<u64>, String> {
    let mut ids = Vec::new();
    for (index, element) in elements.iter().enumerate() {
        ids.push(doc.add_atom(element, Point::new(index as f32 * 42., 0.)));
    }
    for &(a, b, order) in bonds {
        let a = *ids.get(a).ok_or("Missing balancing molecule atom")?;
        let b = *ids.get(b).ok_or("Missing balancing molecule atom")?;
        doc.add_bond(a, b, order, "plain");
    }
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolated_species_does_not_inherit_hydrogen_bonded_charge_or_spin() {
        let mut doc = Document::default();
        let water = doc.add_atom("O", Point::default());
        let neighbor = doc.add_atom("O", Point::new(80., 0.));
        doc.atom_mut(neighbor).unwrap().charge = -1;
        doc.add_bond(water, neighbor, 0, "plain");
        assert_eq!(crate::science::drawn_state(&doc, water), (-1, 1));
        let isolated = molecule(&doc, &[water]).unwrap();
        assert_eq!((isolated.charge, isolated.multiplicity), (0, 1));
        assert_eq!(isolated.formula, "H2O");
        let atom = doc.atom_mut(neighbor).unwrap();
        atom.charge = 0;
        atom.explicit_h = 1;
        atom.no_implicit = true;
        atom.radical_electrons = 1;
        assert_eq!(crate::science::drawn_state(&doc, water), (0, 2));
        let isolated = molecule(&doc, &[water]).unwrap();
        assert_eq!((isolated.charge, isolated.multiplicity), (0, 1));
    }

    #[test]
    fn hydrogen_normalization_keeps_the_two_drawn_amine_pyramids_distinct() {
        let mut doc = Document::default();
        let n = doc.add_atom("N", Point::default());
        let me = doc.add_atom("C", Point::new(-38., 23.));
        let et = doc.add_atom("C", Point::new(38., 23.));
        let end = doc.add_atom("C", Point::new(76., 2.));
        let h = doc.add_atom("H", Point::new(6., 42.));
        doc.add_bond(n, me, 1, "plain");
        doc.add_bond(n, et, 1, "plain");
        doc.add_bond(et, end, 1, "plain");
        doc.add_bond(n, h, 1, "wedge");
        let ids = [n, me, et, end, h];
        let first = molecule(&doc, &ids).unwrap().key;
        doc.bonds[3].display = "hash".into();
        let other = molecule(&doc, &ids).unwrap().key;
        assert_ne!(first, other);
        doc.bonds[3].display = "plain".into();
        let unspecified = molecule(&doc, &ids).unwrap().key;
        assert_ne!(first, unspecified);
        assert_ne!(other, unspecified);

        doc.bonds.swap(0, 1);
        doc.atoms.reverse();
        for (i, atom) in doc.atoms.iter_mut().enumerate() {
            atom.map_num = (i + 7) as u32;
        }
        let mut reordered = vec![h, end, et, me, n];
        for count in 0..=2 {
            if count > 0 {
                let ch = doc.add_atom("H", Point::new(-70., 25. * count as f32));
                doc.add_bond(me, ch, 1, "plain");
                reordered.push(ch);
            }
            for (display, expected) in
                [("wedge", &first), ("hash", &other), ("plain", &unspecified)]
            {
                doc.bonds[3].display = display.into();
                assert_eq!(
                    &molecule(&doc, &reordered).unwrap().key,
                    expected,
                    "{count} drawn C–H bonds"
                );
            }
        }
    }

    #[test]
    fn wedges_with_equivalent_ligands_do_not_split_calculations() {
        // Dimethylamine and isobutane each have equivalent methyl groups.
        for (center, last) in [("N", "H"), ("C", "C")] {
            let mut doc = Document::default();
            let n = doc.add_atom(center, Point::default());
            let a = doc.add_atom("C", Point::new(-38., 23.));
            let b = doc.add_atom("C", Point::new(38., 23.));
            let c = doc.add_atom(last, Point::new(6., 42.));
            for id in [a, b, c] {
                doc.add_bond(n, id, 1, "plain");
            }
            let ids = [n, a, b, c];
            let plain = molecule(&doc, &ids).unwrap().key;
            for display in ["wedge", "hash"] {
                doc.bonds[2].display = display.into();
                assert_eq!(molecule(&doc, &ids).unwrap().key, plain);
            }
            let ch = doc.add_atom("H", Point::new(-70., 45.));
            doc.add_bond(a, ch, 1, "plain");
            assert_eq!(molecule(&doc, &[n, a, b, c, ch]).unwrap().key, plain);
            let ch2 = doc.add_atom("H", Point::new(-46., 64.));
            doc.add_bond(a, ch2, 1, "wedge");
            assert_eq!(molecule(&doc, &[n, a, b, c, ch, ch2]).unwrap().key, plain);
        }
    }

    #[test]
    fn ordinary_h_and_atom_maps_do_not_distinguish_matching_amine_arms() {
        // Diisopropylamine and diprenylamine. An explicit H can make the
        // two terminal methyls look different until hydrogens are folded.
        for prenyl in [false, true] {
            let mut doc = Document::default();
            let n = doc.add_atom("N", Point::default());
            let a = doc.add_atom("C", Point::new(-38., 23.));
            let b = doc.add_atom("C", Point::new(38., 23.));
            let h = doc.add_atom("H", Point::new(6., 42.));
            for id in [a, b, h] {
                doc.add_bond(n, id, 1, "plain");
            }
            let mut add_arm = |s: f32, alpha| {
                let (root, x) = if prenyl {
                    let c = doc.add_atom("C", Point::new(75. * s, 1.));
                    let d = doc.add_atom("C", Point::new(113. * s, 23.));
                    doc.add_bond(alpha, c, 1, "plain");
                    doc.add_bond(c, d, 2, "plain");
                    (d, 113.)
                } else {
                    (alpha, 38.)
                };
                let methyl = doc.add_atom("C", Point::new((x + 37.) * s, 1.));
                let other = doc.add_atom("C", Point::new(x * s, 65.));
                doc.add_bond(root, methyl, 1, "plain");
                doc.add_bond(root, other, 1, "plain");
                methyl
            };
            let methyl = add_arm(-1., a);
            add_arm(1., b);
            let key = |doc: &Document| {
                molecular_identity(&document::prepare(doc).unwrap().state).unwrap()
            };
            let reference = key(&doc);
            if prenyl {
                for (i, atom) in doc.atoms.iter_mut().enumerate() {
                    atom.map_num = i as u32 + 1;
                }
            } else {
                doc.bonds[3].display = "wedge".into();
            }
            let ch = doc.add_atom("H", Point::new(-92., -38.));
            doc.add_bond(methyl, ch, 1, "plain");
            for display in ["wedge", "hash"] {
                doc.bonds[2].display = display.into();
                assert_eq!(key(&doc), reference);
            }
        }
    }

    #[test]
    fn a_wedge_on_methylene_cannot_reverse_the_amine_orientation_key() {
        let mut doc = Document::default();
        let n = doc.add_atom("N", Point::default());
        let a = doc.add_atom("C", Point::new(-38., 23.));
        let b = doc.add_atom("C", Point::new(38., 23.));
        let h = doc.add_atom("H", Point::new(6., 42.));
        let ethyl = doc.add_atom("C", Point::new(-75., 1.));
        let middle = doc.add_atom("C", Point::new(75., 1.));
        let end = doc.add_atom("C", Point::new(110., 22.));
        for (from, to) in [(n, a), (n, b), (a, ethyl), (b, middle), (middle, end)] {
            doc.add_bond(from, to, 1, "plain");
        }
        doc.add_bond(n, h, 1, "wedge");
        let mut ids = vec![n, a, b, h, ethyl, middle, end];
        let wedge = molecule(&doc, &ids).unwrap().key;
        doc.bonds[5].display = "hash".into();
        let hash = molecule(&doc, &ids).unwrap().key;
        assert_ne!(wedge, hash);
        let ch = doc.add_atom("H", Point::new(-46., 64.));
        ids.push(ch);
        doc.add_bond(a, ch, 1, "wedge");
        assert_eq!(molecule(&doc, &ids).unwrap().key, hash);
        doc.bonds[5].display = "wedge".into();
        assert_eq!(molecule(&doc, &ids).unwrap().key, wedge);
    }

    #[test]
    fn normalized_reuse_identity_retains_isotopic_tetrahedral_stereo() {
        let identity =
            |text| molecular_identity(&chemistry::smiles::prepare(text).unwrap().state).unwrap();
        assert_ne!(
            identity("[2H][C@](F)(Cl)Br"),
            identity("[2H][C@@](F)(Cl)Br")
        );
        assert_ne!(identity("[2H][C@](F)(Cl)Br"), identity("[H][C@](F)(Cl)Br"));
    }

    #[test]
    fn enhanced_and_explicit_unknown_stereo_require_the_drawn_instance_fallback() {
        let mut state = chemistry::smiles::prepare("F[C@H](Cl)Br").unwrap().state;
        assert!(molecular_identity(&state).is_some());
        state.metadata.groups.push(chemistry::ranking::StereoGroup {
            kind: 2,
            atoms: vec![1],
            bonds: vec![],
            read_id: 1,
            write_id: 1,
        });
        assert!(molecular_identity(&state).is_none());
        state.metadata.groups.clear();
        state.properties.atoms[1].unknown = true;
        assert!(molecular_identity(&state).is_none());
    }

    #[test]
    fn hydrogen_normalization_decodes_the_private_axial_stereo_markers() {
        let mut state = chemistry::smiles::prepare("Oc1ccccc1-c1ccccc1O")
            .unwrap()
            .state;
        let axis = state
            .graph
            .bonds
            .iter()
            .position(|bond| {
                bond.order == 1
                    && state.graph.atoms[bond.a].aromatic
                    && state.graph.atoms[bond.b].aromatic
            })
            .unwrap();
        let bond = &state.graph.bonds[axis];
        let refs: Vec<_> = [(bond.a, bond.b), (bond.b, bond.a)]
            .into_iter()
            .map(|(end, partner)| {
                state
                    .graph
                    .bonds
                    .iter()
                    .filter_map(|bond| match (bond.a, bond.b) {
                        (a, b) | (b, a) if a == end && b != partner => Some(b),
                        _ => None,
                    })
                    .min()
                    .unwrap()
            })
            .collect();
        state.metadata.bonds[axis].stereo_atoms = refs;
        state.metadata.bonds[axis].stereo = 6;
        let first = molecular_identity(&state).unwrap();
        assert_eq!(
            first,
            crate::molecule_names::canonical_identity(&state).unwrap()
        );
        assert_eq!(first.matches(":90000").count(), 2);
        state.metadata.bonds[axis].stereo = 7;
        let second = molecular_identity(&state).unwrap();
        assert_eq!(
            second,
            crate::molecule_names::canonical_identity(&state).unwrap()
        );
        assert_ne!(first, second);
    }
}
