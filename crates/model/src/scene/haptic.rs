//! An explicit η⁵-Cp graph carries five donor edges for SMILES. Draw their
//! common contact at the ring centre without modifying the editable graph.
use super::graph::Graph;
use crate::{
    aromatic::Circle,
    document::{Bond, Document, Point},
};
use std::{borrow::Cow, collections::HashMap};

/// Unit directions from ring centre to metal, by charged ring atom.
pub(super) type Contacts = HashMap<u64, Point>;

/// Shift a grouped ring's charge off its contact, still inside the ellipse:
/// away from the metal, or upward when the contact runs mostly sideways.
pub(super) fn charge_offset(circle: &Circle, contact: Point) -> Point {
    // The smaller singular value of the projection gives the minor radius.
    let squash = circle.projected_axes.map_or(1., |[u, v]| {
        let sum = u.x * u.x + u.y * u.y + v.x * v.x + v.y * v.y;
        let area = 2. * (u.x * v.y - u.y * v.x).abs();
        ((sum + area).sqrt() - (sum - area).max(0.).sqrt()) / 2.
    });
    let shift = 0.48 * circle.radius * squash;
    let (x, y) = if contact.x.abs() <= contact.y.abs() {
        (-contact.x, -contact.y)
    } else if contact.x > 0. {
        (contact.y, -contact.x)
    } else {
        (-contact.y, contact.x)
    };
    Point::new(shift * x, shift * y)
}

pub(super) fn drawing(doc: &Document) -> (Cow<'_, Document>, Contacts) {
    let mut contacts = Contacts::new();
    let mut drawing = Cow::Borrowed(doc);
    if doc.bonds.iter().filter(|b| b.is_dative()).take(5).count() < 5 {
        return (drawing, contacts);
    }
    // Most coordination spheres consist only of N, O or P donors.
    if !doc.atoms.iter().any(|a| a.element == "C" && a.charge == -1) {
        return (drawing, contacts);
    }
    let faces = crate::attachments::cp::recognize(doc);
    if faces.is_empty() {
        return (drawing, contacts);
    }
    let graph = Graph::new(doc);
    let mut replaced = HashMap::new();
    for face in faces {
        if graph.atom(face.metal).is_none_or(|a| a.depth != 0.)
            || doc.depth_appearance.iter().any(|scope| {
                scope
                    .atoms
                    .iter()
                    .any(|&id| id == face.metal || face.ring.contains(&id))
            })
        {
            continue;
        }
        let mut center = Point::default();
        // A second metal, an edited contact or a projected ring has its
        // own depiction. Never hide one of those bonds behind a group.
        let plain = face.ring.iter().all(|&id| {
            let Some(atom) = graph.atom(id) else {
                return false;
            };
            if atom.depth != 0. {
                return false;
            }
            center = center.offset(atom.position.x / 5., atom.position.y / 5.);
            graph.bonds(id).all(|(_, b)| {
                let other = if b.a == id { b.b } else { b.a };
                if b.is_dative() {
                    b.a == id
                        && b.b == face.metal
                        && b.display == "plain"
                        && b.z_order == 0
                        && !b.projection
                        && b.highlight.is_none()
                        && b.color == crate::palette::Color::Ink
                        && graph.bond_visible(b.a, b.b)
                } else if face.ring.contains(&other) {
                    b.display == "plain" && !b.ring_arc && !b.projection
                } else {
                    // Limit grouping to terminal substituents as in layout.
                    // A fused edge can carry a double bond in another ring.
                    b.order == 1 && graph.degree(other) == 1
                }
            })
        });
        if !plain {
            continue;
        }
        let metal = face.metal;
        let copy = drawing.to_mut();
        // The minus sign belongs to the whole ring: paint it inside, beside
        // the contact that starts at the centre.
        if let Some(charged) = face
            .ring
            .iter()
            .filter_map(|id| graph.atom(*id))
            .find(|a| a.charge == -1)
            && !charged.display.hide_charge
            && !charged.marks.iter().any(|m| m.kind.charge())
            && let Some(atom) = copy.atom_mut(charged.id)
            && let Some(acceptor) = graph.atom(metal)
        {
            atom.display.center_charge_in_ring = true;
            let length = center.distance(acceptor.position).max(f32::EPSILON);
            contacts.insert(
                charged.id,
                Point::new(
                    (acceptor.position.x - center.x) / length,
                    (acceptor.position.y - center.y) / length,
                ),
            );
        }
        let anchor = copy.add_atom("*", center);
        copy.bonds.push(Bond::plain(anchor, metal, 5, "solid"));
        replaced.extend(face.ring.into_iter().map(|id| (id, anchor)));
    }
    if let Cow::Owned(copy) = &mut drawing {
        copy.bonds.retain_mut(|b| {
            if let Some(anchor) = replaced.get(&b.a) {
                if b.is_dative() {
                    return false;
                }
                if replaced.get(&b.b) == Some(anchor) {
                    b.order = 4;
                }
            }
            true
        });
    }
    (drawing, contacts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_unstyled_cp_face_collapses_for_paint() {
        let mut doc = Document::default();
        let fe = doc.add_atom("Fe", Point::new(0., 90.));
        let ring: Vec<_> = (0..5)
            .map(|i| {
                let (s, c) = (std::f32::consts::TAU * i as f32 / 5.).sin_cos();
                doc.add_atom("C", Point::new(40. * c, 25. * s))
            })
            .collect();
        doc.atom_mut(ring[0]).unwrap().charge = -1;
        for i in 0..5 {
            doc.add_bond(ring[i], ring[(i + 1) % 5], 4, "plain");
            doc.add_bond(ring[i], fe, 5, "plain");
        }
        let (view, directions) = drawing(&doc);
        let contacts: Vec<_> = view.bonds.iter().filter(|b| b.is_dative()).collect();
        assert_eq!(contacts.len(), 1);
        assert_eq!((contacts[0].b, contacts[0].display.as_str()), (fe, "solid"));
        // The line starts at the mean of the drawn ring atoms, without a gap.
        let mean = ring.iter().fold(Point::default(), |sum, &id| {
            let p = doc.atom(id).unwrap().position;
            sum.offset(p.x / 5., p.y / 5.)
        });
        assert_eq!(view.atom(contacts[0].a).unwrap().position, mean);
        // The original carbon keeps the charge, painted inside the ellipse
        // on the side away from the metal.
        let charged = view.atom(ring[0]).unwrap();
        assert!(charged.charge == -1 && charged.display.center_charge_in_ring);
        let painted = crate::aromatic::centered_charges(&view);
        assert_eq!((painted.len(), painted[0].1), (1, -1));
        let up = charge_offset(&painted[0].0, directions[&ring[0]]);
        assert!(up.x.abs() < 0.01 && up.y < -2. && up.y > -12.5, "{up:?}");
        for side in [-1., 1.] {
            let sideways = charge_offset(&painted[0].0, Point::new(side, 0.));
            assert!(sideways.x == 0. && (sideways.y - up.y).abs() < 0.01);
        }
        let mut hidden = doc.clone();
        hidden.atom_mut(ring[0]).unwrap().display.hide_charge = true;
        assert!(drawing(&hidden).1.is_empty());
        assert!(!doc.atom(ring[0]).unwrap().display.center_charge_in_ring);
        assert_eq!(doc.bonds.len(), 10);
        let mut tilted = doc.clone();
        tilted.atom_mut(fe).unwrap().depth = 12.;
        assert!(matches!(drawing(&tilted).0, Cow::Borrowed(_)));
        let mut fused = doc.clone();
        let bridge = fused.add_atom("C", Point::new(75., 40.));
        fused.add_bond(ring[0], bridge, 1, "plain");
        fused.add_bond(bridge, ring[1], 1, "plain");
        assert!(matches!(drawing(&fused).0, Cow::Borrowed(_)));
        let last = doc.bonds.last_mut().unwrap();
        last.display = "dashed".into();
        assert!(matches!(drawing(&doc).0, Cow::Borrowed(_)));
        doc.bonds.pop();
        assert!(matches!(drawing(&doc).0, Cow::Borrowed(_)));
    }
}
