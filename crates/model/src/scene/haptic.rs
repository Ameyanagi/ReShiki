//! An explicit η⁵-Cp graph carries five donor edges for SMILES. Draw their
//! common contact at the ring centre without modifying the editable graph.
use super::graph::Graph;
use crate::{
    aromatic::Circle,
    attachments::cp::CpRing,
    bonds::BondPreset,
    document::{Bond, Document, Point},
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
};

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

/// A ring whose five contacts are painted as one line from its centre.
struct Group {
    face: CpRing,
    /// The painted line, still without its ring-centre end.
    line: Bond,
    center: Point,
    /// The atom whose charge is painted inside the ring.
    charged: Option<u64>,
}

/// Where the painted line of each grouped contact starts, by bond index.
/// Picking, erasing and selection follow this line, not the hidden chords.
pub fn contact_starts(doc: &Document) -> HashMap<usize, Point> {
    groups(doc)
        .iter()
        .flat_map(|g| g.face.dative_bonds.map(|bond| (bond, g.center)))
        .collect()
}

/// Rings whose five contacts are currently painted as one line.
pub fn grouped_cp_rings(doc: &Document) -> impl Iterator<Item = CpRing> {
    groups(doc).into_iter().map(|group| group.face)
}

/// The five contacts painted as one line with bond `a`–`b`, by bond index.
pub fn ring_contacts(doc: &Document, a: u64, b: u64) -> Option<[usize; 5]> {
    let (index, bond) = doc.bond_between(a, b)?;
    if !bond.is_dative() {
        return None;
    }
    grouped_cp_rings(doc)
        .map(|face| face.dative_bonds)
        .find(|bonds| bonds.contains(&index))
}

/// Picking any contact of a painted line picks all five.
pub fn complete_ring_lines(doc: &Document, picked: &mut HashSet<usize>) {
    for group in groups(doc) {
        if group.face.dative_bonds.iter().any(|b| picked.contains(b)) {
            picked.extend(group.face.dative_bonds);
        }
    }
}

/// What a picked ring line joins: the ring with its substituents, and the
/// metal. `None` unless `ids` are the two ends of such a line.
pub fn ring_line_atoms(doc: &Document, ids: &[u64]) -> Option<Vec<u64>> {
    let [a, b] = *ids else {
        return None;
    };
    let (index, _) = doc.bond_between(a, b).filter(|(_, b)| b.is_dative())?;
    let face = grouped_cp_rings(doc).find(|face| face.dative_bonds.contains(&index))?;
    let mut atoms = vec![face.metal];
    atoms.extend(face.ring);
    atoms.extend(doc.bonds.iter().filter(|b| !b.is_dative()).filter_map(|b| {
        match (face.ring.contains(&b.a), face.ring.contains(&b.b)) {
            (true, false) => Some(b.b),
            (false, true) => Some(b.a),
            _ => None,
        }
    }));
    Some(atoms)
}

/// A ring drawn with a circle only because its contacts are grouped.
pub(crate) struct PaintedRing {
    ring: [u64; 5],
    charged: Option<u64>,
}

pub(crate) fn painted_rings(doc: &Document) -> Vec<PaintedRing> {
    groups(doc)
        .into_iter()
        .map(|g| PaintedRing {
            ring: g.face.ring,
            charged: g.charged,
        })
        .collect()
}

/// After an edit, rings that lost their metal keep the circle and the minus
/// sign inside it instead of falling back to their stored double bonds.
pub(crate) fn keep_released_rings(doc: &mut Document, rings: &[PaintedRing]) {
    for PaintedRing { ring, charged } in rings {
        if doc
            .bonds
            .iter()
            .any(|b| b.is_dative() && ring.contains(&b.a))
        {
            continue;
        }
        let edges: Vec<_> = doc
            .bonds
            .iter_mut()
            .filter(|b| ring.contains(&b.a) && ring.contains(&b.b))
            .collect();
        if edges.len() != 5 {
            continue;
        }
        let kekule = edges.iter().any(|b| b.order == 2);
        for bond in edges {
            bond.order = 4;
        }
        for atom in doc.atoms.iter_mut().filter(|a| ring.contains(&a.id)) {
            // Only conversion from two single bonds removes an implied H on C⁻.
            if kekule
                && atom.charge == -1
                && atom.explicit_h == 0
                && !atom.no_implicit
                && atom.radical_electrons == 0
                && doc
                    .bonds
                    .iter()
                    .filter(|b| b.a == atom.id || b.b == atom.id)
                    .count()
                    == 2
            {
                atom.explicit_h = 1;
            }
            atom.display.center_charge_in_ring |= charged.is_some();
        }
    }
}

/// Restyles one contact of a ring's line. Only a solid or dashed line keeps
/// its meaning there; other styles leave the contact alone.
pub fn restyle_ring_contact(bond: &mut Bond, preset: BondPreset) -> bool {
    use BondPreset as P;
    match preset {
        P::Single | P::Dative => P::Dative.apply(bond),
        P::SolidDative | P::Dashed => preset.apply(bond),
        _ => return false,
    }
    true
}

fn groups(doc: &Document) -> Vec<Group> {
    let mut groups = Vec::new();
    // Label measurement asks for every atom, so rule out other drawings, and
    // ones already grouped, before recognizing rings.
    if doc.bonds.iter().filter(|b| b.is_dative()).take(5).count() < 5 {
        return groups;
    }
    let donors: HashSet<_> = doc
        .bonds
        .iter()
        .filter(|b| b.is_dative())
        .map(|b| b.a)
        .collect();
    if donors.len() < 5 {
        return groups;
    }
    let charges = |charge| {
        doc.atoms
            .iter()
            .filter(|a| a.element == "C" && a.charge == charge && donors.contains(&a.id))
            .take(4)
            .count()
    };
    if charges(-1) == 0 || charges(0) < 4 {
        return groups;
    }
    let faces = crate::attachments::cp::recognize(doc);
    if faces.is_empty() {
        return groups;
    }
    let graph = Graph::new(doc);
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
        // Contacts styled alike stay one line in that style.
        let [first, ..] = face.dative_bonds;
        let Some(line) = doc.bonds.get(first) else {
            continue;
        };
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
                        && matches!(b.display.as_str(), "plain" | "solid" | "dashed")
                        && b.display == line.display
                        && b.z_order == line.z_order
                        && !b.projection
                        && b.highlight == line.highlight
                        && b.highlight_style == line.highlight_style
                        && b.color == line.color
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
        let charged = face
            .ring
            .iter()
            .filter_map(|id| graph.atom(*id))
            .find(|a| a.charge == -1)
            .filter(|a| !a.display.hide_charge && !a.marks.iter().any(|m| m.kind.charge()))
            .map(|a| a.id);
        let display = if line.display == "plain" {
            "solid"
        } else {
            &line.display
        };
        let line = Bond {
            color: line.color,
            z_order: line.z_order,
            highlight: line.highlight,
            highlight_style: line.highlight_style,
            ..Bond::plain(0, face.metal, 5, display)
        };
        groups.push(Group {
            face,
            line,
            center,
            charged,
        });
    }
    groups
}

/// The drawing as painted, for measuring labels: a metal's charge avoids the
/// painted lines, and a ring's charge leaves its carbon. Passes over many
/// labels take this once; measuring in the result does not group again.
pub fn label_view(doc: &Document) -> Cow<'_, Document> {
    drawing(doc).0
}

pub(super) fn drawing(doc: &Document) -> (Cow<'_, Document>, Contacts) {
    let mut contacts = Contacts::new();
    let mut drawing = Cow::Borrowed(doc);
    let mut replaced = HashMap::new();
    for Group {
        face,
        mut line,
        center,
        charged,
    } in groups(doc)
    {
        let metal = face.metal;
        let copy = drawing.to_mut();
        // The minus sign belongs to the whole ring: paint it inside, beside
        // the contact that starts at the centre.
        if let Some(charged) = charged
            && let Some(atom) = copy.atom_mut(charged)
            && let Some(acceptor) = doc.atom(metal)
        {
            atom.display.center_charge_in_ring = true;
            let length = center.distance(acceptor.position).max(f32::EPSILON);
            contacts.insert(
                charged,
                Point::new(
                    (acceptor.position.x - center.x) / length,
                    (acceptor.position.y - center.y) / length,
                ),
            );
        }
        let anchor = copy.add_atom("*", center);
        // Like a drawn ring centre, it keeps ring and metal one molecule.
        if let Some(atom) = copy.atom_mut(anchor) {
            atom.attachment = Some(crate::attachments::Kind::MultiCenter);
            atom.centroid = face.ring.to_vec();
        }
        line.a = anchor;
        copy.bonds.push(line);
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
    fn released_and_copied_rings_keep_their_chemistry() {
        let (mut doc, fe, ring) = half_sandwich();
        for (bond, order) in doc.bonds.iter_mut().step_by(2).zip([1, 2, 1, 2, 1]) {
            bond.order = order;
        }
        let text = |doc: &Document| {
            let state = crate::chemistry::document::prepare(doc).unwrap().state;
            crate::chemistry::smiles::write::write(&state, Default::default())
                .unwrap()
                .text
        };
        for methyls in [0, 1, 5] {
            let mut doc = doc.clone();
            for &id in ring.iter().take(methyls) {
                let at = doc.atom(id).unwrap().position;
                let methyl = doc.add_atom("C", at.offset(at.x, at.y));
                doc.add_bond(id, methyl, 1, "plain");
            }
            let mut kekule = doc.clone();
            kekule.bonds.retain(|b| !b.is_dative());
            kekule.atoms.retain(|a| a.id != fe);
            let mut released = doc.clone();
            released.delete(&[fe]);
            assert_eq!(text(&released), text(&kekule), "{methyls} methyls");
            // A copy without the metal looks and reads the same.
            let ligand: Vec<_> = kekule.atoms.iter().map(|a| a.id).collect();
            let copied = crate::editing::selection(&doc, &ligand);
            assert_eq!(text(&copied), text(&kekule), "{methyls} methyls");
            assert!(copied.bonds.iter().filter(|b| b.order == 4).count() == 5);
            assert_eq!(crate::aromatic::centered_charges(&copied).len(), 1);
            // The picked line stands for the ring, its substituents and metal.
            let line = ring_line_atoms(&doc, &[ring[2], fe]).unwrap();
            assert_eq!(line.len(), doc.atoms.len());
            let moved = crate::attachments::movement_selection(&doc, &[ring[2], fe]);
            assert_eq!(moved.len(), doc.atoms.len());
            let copy = crate::editing::selection(&doc, &[ring[2], fe]);
            assert_eq!(copy.bonds.len(), doc.bonds.len());
        }
        assert!(ring_line_atoms(&doc, &ring[..2]).is_none());
    }

    #[test]
    fn releasing_an_aromatic_ring_does_not_add_hydrogen() {
        use crate::chemistry::document::drawing_graph;

        let (mut doc, fe, ring) = half_sandwich();
        let mut ligand = doc.clone();
        ligand.bonds.retain(|b| !b.is_dative());
        ligand.atoms.retain(|a| a.id != fe);
        let expected = drawing_graph(&ligand).unwrap();
        let copy = crate::editing::selection(&doc, &ring);
        doc.delete(&[fe]);
        for released in [&doc, &copy] {
            assert_eq!(drawing_graph(released).unwrap(), expected);
            assert_eq!(crate::aromatic::centered_charges(released).len(), 1);
        }
    }

    #[test]
    fn transforming_a_picked_line_moves_its_ring_substituents_and_metal() {
        use crate::editing::{self, Transform};

        let (mut doc, fe, ring) = half_sandwich();
        let methyl = doc.add_atom("C", Point::new(80., 0.));
        doc.add_bond(ring[0], methyl, 1, "plain");
        let line = [ring[0], fe];
        let whole = doc.all_ids();
        let cl = doc.add_atom("Cl", Point::new(60., 90.));
        doc.add_bond(cl, fe, 5, "plain");
        assert_eq!(
            editing::rotation_center(&doc, &line),
            editing::rotation_center(&doc, &whole)
        );
        for transform in [
            Transform::Rotate(45.),
            Transform::FlipHorizontal,
            Transform::FlipVertical,
            Transform::TiltX(25.),
            Transform::TiltY(40.),
        ] {
            let mut actual = doc.clone();
            let mut expected = doc.clone();
            editing::transform(&mut actual, &line, transform);
            editing::transform(&mut expected, &whole, transform);
            assert_eq!(actual, expected, "{transform:?}");
            assert_eq!(actual.bonds, doc.bonds);
            let tilted = matches!(transform, Transform::TiltX(_) | Transform::TiltY(_));
            assert_eq!(contact_starts(&actual).is_empty(), tilted);
        }
        let pivot = Point::new(-10., 20.);
        let mut actual = doc.clone();
        let mut expected = doc.clone();
        editing::transform_about(&mut actual, &line, pivot, 1.5, 30.);
        editing::transform_about(&mut expected, &whole, pivot, 1.5, 30.);
        assert_eq!(actual, expected);
        editing::scale_axes_about(&mut actual, &line, pivot, 1., 2.);
        editing::scale_axes_about(&mut expected, &whole, pivot, 1., 2.);
        assert_eq!(actual, expected);
        crate::projection::tilt(&mut actual, &line, 20., true);
        crate::projection::tilt(&mut expected, &whole, 20., true);
        assert_eq!(actual, expected);
    }

    #[test]
    fn ring_line_swatch_includes_every_atom_that_would_be_painted() {
        let (mut doc, fe, ring) = half_sandwich();
        let ids = [ring[0], fe];
        let yellow = crate::palette::Color::Custom([250, 220, 80]);
        crate::highlights::apply(&mut doc, &ids, Some(yellow));
        doc.atom_mut(ring[3]).unwrap().display.highlight = None;
        let colors = crate::highlights::selected_colors(&doc, &ids);
        assert!(colors.contains(&None));
        assert!(colors.contains(&Some(yellow)));
        assert_eq!(
            colors,
            crate::highlights::selected_colors(&doc, &doc.all_ids())
        );
    }

    #[test]
    fn solid_and_highlighted_contacts_stay_one_line() {
        let (mut doc, fe, ring) = half_sandwich();
        for bond in doc.bonds.iter_mut().filter(|b| b.is_dative()) {
            assert!(restyle_ring_contact(bond, BondPreset::SolidDative));
            assert_eq!(BondPreset::of(bond), Some(BondPreset::SolidDative));
        }
        assert_eq!(contact_starts(&doc).len(), 5);
        for ids in [vec![ring[0], fe], vec![ring[0], ring[1], fe]] {
            let mut doc = doc.clone();
            for rgb in [[250, 220, 80], [0, 100, 255]] {
                let color = crate::palette::Color::Custom(rgb);
                crate::highlights::apply(&mut doc, &ids, Some(color));
                let view = label_view(&doc);
                let line = view.bonds.iter().find(|b| b.is_dative()).unwrap();
                assert_eq!(line.highlight, Some(color));
                assert_eq!(contact_starts(&doc).len(), 5);
            }
            crate::highlights::apply(&mut doc, &ids, None);
            assert!(!crate::highlights::any(&doc));
        }
    }

    fn half_sandwich() -> (Document, u64, Vec<u64>) {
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
        (doc, fe, ring)
    }

    #[test]
    fn picking_erasing_and_bounds_follow_the_painted_contact() {
        let (doc, fe, ring) = half_sandwich();
        // Halfway along the hidden contact of the outermost carbon.
        let (blank, line) = (Point::new(20., 45.), Point::new(0., 60.));
        assert_eq!(crate::editing::nearest_bond(&doc, blank, 4.), None);
        let hit = crate::editing::nearest_bond(&doc, line, 4.).unwrap();
        assert!(doc.bonds[hit].is_dative());
        let mut missed = doc.clone();
        crate::erasing::stroke(&mut missed, blank, blank, 4.);
        assert_eq!(missed.bonds.len(), 10);
        let mut erased = doc.clone();
        crate::erasing::stroke(&mut erased, line, line, 4.);
        assert_eq!((erased.bonds.len(), erased.atoms.len()), (5, 6));
        // Losing the line or the metal leaves the ring looking the same.
        let mut stored = doc.clone();
        for (bond, order) in stored.bonds.iter_mut().step_by(2).zip([1, 2, 1, 2, 1]) {
            bond.order = order;
        }
        let mut without_metal = stored.clone();
        without_metal.delete(&[fe]);
        let mut without_line = stored.clone();
        crate::erasing::stroke(&mut without_line, line, line, 4.);
        for released in [&without_metal, &without_line] {
            assert_eq!(released.bonds.len(), 5);
            assert!(released.bonds.iter().all(|b| b.order == 4));
            let painted = crate::aromatic::centered_charges(released);
            assert_eq!((painted.len(), painted[0].1), (1, -1));
        }
        // A ring that loses an atom keeps its stored bonds.
        let mut broken = stored.clone();
        broken.delete(&[ring[2]]);
        assert!(broken.bonds.iter().all(|b| b.order != 4));
        // The charge is inside the ring, so none is measured beside the atom.
        let charged = doc.atom(ring[0]).unwrap();
        assert!(crate::scene::atom_label_ink_bounds(charged, &doc).is_none());
        let ink = crate::scene::attachment_ink::AttachmentInk::new(&doc);
        assert!((0..10).all(|i| ink.bond(i, 0.5) != doc.bonds[i].is_dative()));
        // A ring too small for a circle keeps the sign beside its atom.
        let mut small = doc.clone();
        for atom in &mut small.atoms {
            atom.position = Point::new(atom.position.x * 0.1, atom.position.y * 0.1);
        }
        let charged = small.atom(ring[0]).unwrap();
        assert!(crate::scene::atom_label_ink_bounds(charged, &small).is_some());
        // Kekulé bonds are painted as the same circle.
        let mut kekule = doc.clone();
        for (bond, order) in kekule.bonds.iter_mut().step_by(2).zip([1, 2, 1, 2, 1]) {
            bond.order = order;
        }
        kekule
            .atom_mut(ring[0])
            .unwrap()
            .display
            .center_charge_in_ring = true;
        let charged = kekule.atom(ring[0]).unwrap();
        assert!(crate::scene::atom_label_ink_bounds(charged, &kekule).is_none());
        // A charge mark hides wherever the ring already shows the sign.
        let owner = kekule.atom(ring[0]).unwrap();
        let mark = crate::scientific::AtomMark {
            id: None,
            kind: crate::scientific::MarkKind::Charge,
            offset: Point::new(10., 0.),
            angle: 0.,
            size_pt: None,
        };
        assert!(!crate::scientific::mark_drawn(&kekule, owner, &mark));
        // Depth fading sees one line, starting at the ring centre.
        let sources = crate::scene::occlusion_ink(&doc);
        assert_eq!(sources.iter().filter(|s| s.owners.contains(&fe)).count(), 2);
    }

    #[test]
    fn metal_charge_is_measured_where_it_is_painted() {
        let (mut doc, fe, _) = half_sandwich();
        doc.atom_mut(fe).unwrap().charge = 4;
        let metal = doc.atom(fe).unwrap().position;
        for degrees in [35_f32, 90., 145.] {
            let (s, c) = degrees.to_radians().sin_cos();
            let cl = doc.add_atom("Cl", metal.offset(65. * c, 65. * s));
            doc.add_bond(cl, fe, 5, "plain");
        }
        let painted: Vec<_> = crate::scene::primitives(&doc)
            .into_iter()
            .filter(
                |p| matches!(p, crate::scene::Primitive::Text { text, .. } if text.contains('4')),
            )
            .collect();
        assert_eq!(painted.len(), 1);
        let measured = crate::scene::atom_label_ink_boxes(doc.atom(fe).unwrap(), &doc);
        let glyphs = crate::scene::label_ink_boxes(&painted);
        assert!(!glyphs.is_empty());
        for (lo, hi) in glyphs {
            assert!(
                measured
                    .iter()
                    .any(|(a, b)| a.distance(lo) < 0.01 && b.distance(hi) < 0.01),
                "{lo:?} {hi:?} missing from {measured:?}"
            );
            let hit = crate::scene::atom_label_hit(&doc, lo.lerp(hi, 0.5), 0.);
            assert_eq!(hit, Some(fe));
        }
    }

    #[test]
    fn neutral_labels_and_numbers_are_measured_where_they_are_painted() {
        let (mut doc, fe, ring) = half_sandwich();
        doc.atom_mut(fe).unwrap().explicit_h = 1;
        let neutral = doc.atom_mut(ring[1]).unwrap();
        neutral.display.number = Some(crate::atom_labels::Number {
            text: "7".into(),
            offset: None,
            style: crate::atom_labels::number_style(),
        });
        let painted = crate::scene::primitives(&doc);
        let painted = |wanted: &str| {
            let texts: Vec<_> = painted
                .iter()
                .filter(
                    |p| matches!(p, crate::scene::Primitive::Text { text, .. } if text == wanted),
                )
                .cloned()
                .collect();
            let boxes = crate::scene::label_ink_boxes(&texts);
            assert_eq!(boxes.len(), 1, "{wanted}");
            boxes[0]
        };
        let near = |boxes: &[(Point, Point)], (lo, hi): (Point, Point)| {
            boxes
                .iter()
                .any(|(a, b)| a.distance(lo) < 0.01 && b.distance(hi) < 0.01)
        };
        let hydrogen = painted("H");
        let metal = doc.atom(fe).unwrap();
        assert!(near(
            &crate::scene::atom_label_ink_boxes(metal, &doc),
            hydrogen
        ));
        let center = hydrogen.0.lerp(hydrogen.1, 0.5);
        let mut erased = doc.clone();
        crate::erasing::stroke(&mut erased, center, center, 0.5);
        assert!(erased.atom(fe).is_none());
        assert!(near(
            &crate::scene::participant_label_ink_boxes(&doc, &[ring[1]]),
            painted("7")
        ));
        // Shifts and stereo groups are laid out around the whole complex.
        let mut labelled = doc.clone();
        for (id, text) in [(ring[3], "68.5 ppm"), (fe, "-12.0 ppm")] {
            let atom = labelled.atom_mut(id).unwrap();
            atom.display.number = Some(crate::atom_labels::Number {
                text: text.into(),
                offset: None,
                style: crate::atom_labels::number_style(),
            });
            atom.cip_label = Some("R".into());
            atom.display.stereo_group.show = Some(true);
        }
        labelled.atom_mut(fe).unwrap().stereo_group = Some(crate::stereo_groups::StereoGroup {
            kind: crate::stereo_groups::Kind::And,
            number: 1,
        });
        let spots = |doc: &Document| -> Vec<_> {
            crate::atom_labels::indicators(doc)
                .into_iter()
                .map(|i| (i.text, i.center))
                .collect()
        };
        let measured = spots(&labelled);
        assert!(measured.iter().any(|(text, _)| text == "abs"));
        assert_eq!(measured, spots(&label_view(&labelled)));
        // Ring centres stay internal, and a grouped view is not grouped again.
        crate::scene::atom_label_hit_where(&doc, Point::default(), 5., |id| {
            assert!(doc.atom(id).is_some());
            true
        });
        assert!(matches!(label_view(&label_view(&doc)), Cow::Borrowed(_)));
    }

    #[test]
    fn only_a_complete_unstyled_cp_face_collapses_for_paint() {
        let (mut doc, fe, ring) = half_sandwich();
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
        // Contacts styled alike are painted as one line in that style.
        let mut styled = doc.clone();
        for bond in styled.bonds.iter_mut().filter(|b| b.is_dative()) {
            assert!(restyle_ring_contact(bond, BondPreset::Dashed));
            bond.z_order = 2;
        }
        let view = label_view(&styled);
        let lines: Vec<_> = view.bonds.iter().filter(|b| b.is_dative()).collect();
        assert_eq!(lines.len(), 1);
        assert_eq!((lines[0].display.as_str(), lines[0].z_order), ("dashed", 2));
        styled
            .bonds
            .iter_mut()
            .find(|b| b.is_dative())
            .unwrap()
            .display = "plain".into();
        assert!(matches!(label_view(&styled), Cow::Borrowed(_)));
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
