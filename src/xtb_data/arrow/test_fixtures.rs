//! Shared mapped reaction drawings for arrow and desktop tests.
use super::fixture_crate::{
    document::{Arrow, Document, Point},
    reactions::{Participant, Reaction},
};
use std::collections::BTreeMap;

pub fn molecule(
    doc: &mut Document,
    atoms: &[(&str, u32)],
    bonds: &[(u32, u32, u8)],
) -> BTreeMap<u32, u64> {
    let map: BTreeMap<_, _> = atoms
        .iter()
        .map(|&(element, number)| {
            let id = doc.add_atom(element, Point::new(doc.atoms.len() as f32 * 28., 0.));
            doc.atom_mut(id).unwrap().map_num = number;
            (number, id)
        })
        .collect();
    for &(a, b, order) in bonds {
        doc.add_bond(map[&a], map[&b], order, "plain");
    }
    map
}

pub fn assign(
    doc: &mut Document,
    reactants: &[&BTreeMap<u32, u64>],
    products: &[&BTreeMap<u32, u64>],
) -> u64 {
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::default(),
        Point::new(100., 0.),
        Default::default(),
        Default::default(),
    ));
    let participants = |molecules: &[&BTreeMap<u32, u64>]| {
        molecules
            .iter()
            .map(|molecule| Participant {
                atoms: molecule.values().copied().collect(),
                coefficient: 1,
            })
            .collect()
    };
    let mut reaction = Reaction::new(arrow);
    reaction.reactants = participants(reactants);
    reaction.products = participants(products);
    doc.reactions.push(reaction);
    doc.validate().unwrap();
    arrow
}

pub fn claisen() -> (Document, u64) {
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("O", 3), ("C", 4), ("C", 5), ("C", 6)];
    let left = molecule(
        &mut doc,
        &atoms,
        &[(1, 2, 2), (2, 3, 1), (3, 4, 1), (4, 5, 1), (5, 6, 2)],
    );
    let right = molecule(
        &mut doc,
        &atoms,
        &[(2, 3, 2), (1, 2, 1), (1, 6, 1), (5, 6, 1), (4, 5, 2)],
    );
    let arrow = assign(&mut doc, &[&left], &[&right]);
    (doc, arrow)
}

pub fn hydrogen_transfer() -> (Document, u64) {
    let mut doc = Document::default();
    let atoms = [("C", 1), ("C", 2), ("O", 3), ("C", 4), ("H", 5)];
    let left = molecule(
        &mut doc,
        &atoms,
        &[(1, 4, 1), (2, 4, 1), (3, 4, 2), (2, 5, 1)],
    );
    let right = molecule(
        &mut doc,
        &atoms,
        &[(1, 4, 1), (2, 4, 2), (3, 4, 1), (2, 5, 1)],
    );
    let arrow = assign(&mut doc, &[&left], &[&right]);
    (doc, arrow)
}

pub fn diels_alder() -> (Document, u64) {
    let mut doc = Document::default();
    let diene = molecule(
        &mut doc,
        &[("C", 1), ("C", 2), ("C", 3), ("C", 4)],
        &[(1, 2, 2), (2, 3, 1), (3, 4, 2)],
    );
    let ethylene = molecule(&mut doc, &[("C", 5), ("C", 6)], &[(5, 6, 2)]);
    let ring = molecule(
        &mut doc,
        &(1..=6).map(|number| ("C", number)).collect::<Vec<_>>(),
        &[
            (1, 2, 1),
            (2, 3, 2),
            (3, 4, 1),
            (4, 5, 1),
            (5, 6, 1),
            (6, 1, 1),
        ],
    );
    let arrow = assign(&mut doc, &[&diene, &ethylene], &[&ring]);
    (doc, arrow)
}
