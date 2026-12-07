//! Ionic endpoints shared with the desktop review tests.
use super::fixture_crate::document::{Arrow, Document, Point};
use super::fixture_crate::reactions::{Participant, Reaction};

pub(crate) fn ions(extra_chloride: bool) -> (Document, u64) {
    let mut doc = Document::default();
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(50., 0.),
        Point::new(150., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut reaction = Reaction::new(arrow);
    for (product, atoms) in [
        (false, &mut reaction.reactants),
        (true, &mut reaction.products),
    ] {
        let x = if product { 185. } else { 0. };
        let na = doc.add_atom("Na", Point::new(x, 0.));
        let sodium = doc.atom_mut(na).unwrap();
        sodium.charge = 1;
        sodium.map_num = 1;
        atoms.push(Participant {
            atoms: vec![na],
            coefficient: 1,
        });
        if product || !extra_chloride {
            let cl = doc.add_atom("Cl", Point::new(x + 22., 0.));
            let chloride = doc.atom_mut(cl).unwrap();
            chloride.charge = -1;
            chloride.map_num = 2;
            atoms.push(Participant {
                atoms: vec![cl],
                coefficient: 1,
            });
        }
    }
    doc.reactions.push(reaction);
    (doc, arrow)
}
