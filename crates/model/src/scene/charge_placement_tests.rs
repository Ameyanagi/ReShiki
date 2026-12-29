use super::*;
use crate::{
    atom_labels::HydrogenPosition,
    scientific::{AtomMark, MarkKind},
    typography::TextStyle,
};

const CE40: &str = include_str!(
    "../../../../tests/fixtures/coordination/integration-review/co-en3-six-contacts-ce40.rsk"
);

fn chelate(two_contacts: bool) -> Document {
    serde_json::from_str(if two_contacts {
        include_str!(
            "../../../../tests/fixtures/coordination/windows-native-20261010/co-en-windows-chelate-after.rsk"
        )
    } else {
        include_str!("../../../../tests/fixtures/coordination/join-shortcut/co-en3-cmd-j-native.rsk")
    })
    .unwrap()
}

#[test]
fn shared_neighbor_measurements_match_fresh_labels_in_both_orders() {
    let mut doc = chelate(false);
    for pass in 0..2 {
        if pass == 1 {
            for atom in &mut doc.atoms {
                atom.position = atom.position.turned(Point::default(), 35.);
            }
            doc.atom_mut(2).unwrap().display.hydrogen_position = HydrogenPosition::Left;
        }
        let fresh = |a: &Atom| LabelInk::new(&doc).ink_boxes(a);
        let forward = LabelInk::new(&doc);
        let graph = graph::Graph::new(&doc);
        let reverse = LabelInk {
            view: &doc,
            isotopes: HydrogenIsotopeLabels::indexed(&doc, &graph),
        };
        for atom in &doc.atoms {
            assert_eq!(forward.ink_boxes(atom), fresh(atom));
        }
        assert!(!forward.isotopes.nearby_ink.borrow().is_empty());
        for atom in doc.atoms.iter().rev() {
            assert_eq!(reverse.ink_boxes(atom), fresh(atom));
        }
        assert!(!reverse.isotopes.nearby_ink.borrow().is_empty());
    }
}

fn charge_run(doc: &Document, atom: u64, text: &str) -> Point {
    atom_label_runs(doc.atom(atom).unwrap(), doc)
        .into_iter()
        .find_map(|run| match run {
            Primitive::Text {
                position,
                text: content,
                ..
            } if content == text => Some(position),
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing {text} on atom {atom}"))
}

/// Inspect actual shaft/head primitives, their donor direction, and the ink
/// they approach. Counting graph contacts alone would miss the original bug.
fn assert_contacts_painted(doc: &Document, expected: usize) {
    let ink: Vec<_> = doc
        .atoms
        .iter()
        .flat_map(|a| {
            atom_label(a, doc).into_iter().flat_map(move |run| {
                let text = match &run {
                    Primitive::Text { text, .. } => text.clone(),
                    _ => String::new(),
                };
                label_ink_boxes(&[run])
                    .into_iter()
                    .map(move |ink| (a.id, text.clone(), ink))
            })
        })
        .collect();
    let rendered = primitives(doc);
    let heads: Vec<_> = rendered
        .iter()
        .filter_map(|p| match p {
            Primitive::Polygon(points) if points.len() == 3 => Some(points),
            _ => None,
        })
        .collect();
    assert_eq!(heads.len(), expected, "Actual directed arrowhead count");
    for bond in doc.bonds.iter().filter(|b| b.order == 5) {
        let donor = doc.atom(bond.a).unwrap().position;
        let metal = doc.atom(bond.b).unwrap().position;
        let length = donor.distance(metal);
        let ux = (metal.x - donor.x) / length;
        let uy = (metal.y - donor.y) / length;
        let along = |p: Point| (p.x - donor.x) * ux + (p.y - donor.y) * uy;
        let across = |p: Point| (p.x - donor.x) * uy - (p.y - donor.y) * ux;
        let base =
            |h: &[Point]| along(Point::new((h[1].x + h[2].x) * 0.5, (h[1].y + h[2].y) * 0.5));
        let head = heads
            .iter()
            .find(|h| {
                across(h[0]).abs() < 0.002
                    && along(h[0]) > base(h) + 3.9
                    && (0. ..length).contains(&along(h[0]))
            })
            .unwrap_or_else(|| panic!("Missing donor {} → metal {} head", bond.a, bond.b));
        // The shaft ends inside its head, so no round cap pokes past the tip.
        let (start, end, width) = rendered
            .iter()
            .find_map(|p| match p {
                Primitive::Line(start, end, width)
                    if across(*start).abs() < 0.002
                        && across(*end).abs() < 0.002
                        && (base(head)..along(head[0])).contains(&along(*end)) =>
                {
                    Some((*start, *end, *width))
                }
                _ => None,
            })
            .unwrap_or_else(|| {
                panic!(
                    "{} → {} head lacks its incident shaft ending inside it",
                    bond.a, bond.b
                )
            });
        assert!(
            along(start) < along(end),
            "Shaft still points donor → metal"
        );
        assert!(
            along(head[0]) - along(start) >= 2. * (along(head[0]) - base(head)),
            "{} → {} visible span collapsed under its head",
            bond.a,
            bond.b
        );
        for step in 0..=100 {
            let t = step as f32 / 100.;
            let p = start.offset((end.x - start.x) * t, (end.y - start.y) * t);
            for (owner, text, (lo, hi)) in &ink {
                assert!(
                    p.x + width / 2. <= lo.x
                        || p.x - width / 2. >= hi.x
                        || p.y + width / 2. <= lo.y
                        || p.y - width / 2. >= hi.y,
                    "{} → {} shaft crosses {text:?} of atom {owner} at {p:?}",
                    bond.a,
                    bond.b
                );
            }
        }
    }
}

fn assert_native_contact_fixture(two: bool) {
    let doc = chelate(two);
    let native = serde_json::to_vec(&doc).unwrap();
    assert_contacts_painted(&doc, if two { 2 } else { 6 });
    assert_eq!(doc.atom(1).unwrap().charge, 3);
    charge_run(&doc, 1, "3+");
    let svg = svg(&doc);
    let tree = roxmltree::Document::parse(&svg).unwrap();
    assert_eq!(
        tree.descendants()
            .filter(|n| n.has_tag_name("polygon"))
            .count(),
        if two { 2 } else { 6 }
    );
    assert!(svg.contains(">3+</text>"), "Figure export retains +3");
    assert_eq!(serde_json::to_vec(&doc).unwrap(), native);
}

#[test]
fn actual_two_contact_chelate_keeps_charge_and_all_directed_arrows() {
    assert_native_contact_fixture(true);
}

#[test]
fn native_six_contact_chelate_keeps_charge_and_all_directed_arrows() {
    assert_native_contact_fixture(false);
}

fn assert_contact_font_and_transform_cases(two: bool) {
    assert_font_and_transform_cases(|| chelate(two), if two { 2 } else { 6 });
}

fn assert_font_and_transform_cases(fixture: impl Fn() -> Document, contacts: usize) {
    for size in [8., 10., 18.] {
        for bold in [false, true] {
            for reflected in [false, true] {
                for degrees in (0..360).step_by(30) {
                    let mut doc = fixture();
                    for atom in &mut doc.atoms {
                        if reflected {
                            atom.position.x = -atom.position.x;
                        }
                    }
                    let ids = doc.all_ids();
                    // Preserve the physical label/bond ratio for large
                    // fonts; truly label-covered short bonds stay hidden.
                    crate::editing::transform_about(
                        &mut doc,
                        &ids,
                        Point::default(),
                        (size / 10_f32).max(1.),
                        degrees as f32,
                    );
                    for atom in &mut doc.atoms {
                        atom.text_style = Some(TextStyle {
                            size_pt: size,
                            bold,
                            ..Default::default()
                        });
                    }
                    assert_contacts_painted(&doc, contacts);
                    charge_run(&doc, 1, "3+");
                }
            }
        }
    }
}

#[test]
fn two_contact_charge_placement_survives_rotation_reflection_and_font_styles() {
    assert_contact_font_and_transform_cases(true);
}

#[test]
fn native_six_contact_charge_placement_survives_rotation_reflection_and_font_styles() {
    assert_contact_font_and_transform_cases(false);
}

/// Charge and H-count scripts never trim a contact, so no font metric can
/// collapse a span under its head (the Linux five-of-six heads).
#[test]
fn six_contact_span_never_collapses() {
    assert_font_and_transform_cases(|| serde_json::from_str(CE40).unwrap(), 6);
}

#[test]
fn clear_automatic_charges_keep_the_exact_existing_layout() {
    for charge in [-3, -1, 1, 3] {
        let mut doc = Document::default();
        let n = doc.add_atom("N", Point::default());
        let c = doc.add_atom("C", Point::new(-90., 0.));
        doc.add_bond(n, c, 1, "plain");
        let atom = doc.atom_mut(n).unwrap();
        atom.charge = charge;
        atom.explicit_h = 2;
        atom.no_implicit = true;
        atom.isotope = 15;
        atom.display.hydrogen_position = HydrogenPosition::Right;
        atom.radical_electrons = 1;
        assert_eq!(
            format!("{:?}", atom_label_runs(doc.atom(n).unwrap(), &doc)),
            format!(
                "{:?}",
                atom_label_runs_with_charge_layout(
                    doc.atom(n).unwrap(),
                    &doc,
                    ChargeLayout::Unplaced
                )
            ),
            "Clear {charge} charge/H/isotope/radical layout changed"
        );
    }
}

fn charge_ink(doc: &Document, id: u64, text: &str) -> Vec<(Point, Point)> {
    let runs: Vec<_> = atom_label_runs(doc.atom(id).unwrap(), doc)
        .into_iter()
        .filter(|run| matches!(run, Primitive::Text { text: content, .. } if content == text))
        .collect();
    label_ink_boxes(&runs)
}

#[test]
fn halide_charge_stays_near_its_label_and_clear_of_its_lone_pairs() {
    for element in ["Cl", "Br"] {
        for font_size_pt in [10., 12.] {
            let mut doc = Document::default();
            doc.drawing_style.font_size_pt = font_size_pt;
            let scale = font_size_pt / 10.;
            let id = doc.add_atom(element, Point::default());
            let atom = doc.atom_mut(id).unwrap();
            atom.charge = -1;
            atom.no_implicit = true;
            atom.label_h = 0;
            atom.marks = [
                (21., 0., 90.),
                (0., 16.8, 0.),
                (-21., 0., 90.),
                (0., -16.8, 0.),
            ]
            .map(|(x, y, angle)| AtomMark {
                id: None,
                kind: MarkKind::LonePair,
                offset: Point::new(x * scale, y * scale),
                angle,
                size_pt: None,
            })
            .to_vec();

            let (label_lo, label_hi) = charge_ink(&doc, id, element)[0];
            let charge = charge_ink(&doc, id, "−")[0];
            let distance_from_label = |(lo, hi): (Point, Point)| {
                let dx = (label_lo.x - hi.x).max(lo.x - label_hi.x).max(0.);
                let dy = (label_lo.y - hi.y).max(lo.y - label_hi.y).max(0.);
                dx.hypot(dy)
            };
            let parts = crate::scientific::document_mark_parts(doc.atom(id).unwrap(), &doc);
            assert_eq!(parts.len(), 8);
            let farthest_dot = parts
                .iter()
                .flat_map(|part| {
                    part.commands
                        .iter()
                        .flat_map(crate::graphics::PathCommand::iter_points)
                })
                .map(|point| distance_from_label((point, point)))
                .fold(0., f32::max);
            assert!(charge.0.x > label_hi.x, "{element}− at {font_size_pt} pt");
            assert!(
                distance_from_label(charge) < farthest_dot,
                "{element}− at {font_size_pt} pt is farther from its label than its dots"
            );
            let (lo, hi) = charge;
            let minimum_gap = doc.drawing_style.font_size() * 0.20;
            for (index, part) in parts.into_iter().enumerate() {
                let mut points = part
                    .commands
                    .iter()
                    .flat_map(crate::graphics::PathCommand::iter_points);
                let first = points.next().expect("a lone-pair dot has path points");
                let (a, b) = points.fold((first, first), |(a, b), p| {
                    (
                        Point::new(a.x.min(p.x), a.y.min(p.y)),
                        Point::new(b.x.max(p.x), b.y.max(p.y)),
                    )
                });
                let stroke = part.style.width() * 0.5;
                let gap = (a.x - hi.x).max(lo.x - b.x).max(a.y - hi.y).max(lo.y - b.y) - stroke;
                assert!(
                    gap + 0.001 >= minimum_gap,
                    "{element}− at {font_size_pt} pt clears dot {index} by {gap}, expected {minimum_gap}"
                );
            }
        }
    }
}

#[test]
fn crowded_lone_pairs_can_use_a_slot_with_standard_clearance() {
    let mut doc = Document::default();
    let id = doc.add_atom("Cl", Point::default());
    let atom = doc.atom_mut(id).unwrap();
    atom.charge = -1;
    atom.no_implicit = true;
    atom.label_h = 0;
    let usual = charge_run(&doc, id, "−");
    doc.atom_mut(id).unwrap().marks = [
        (-34., -61., 0., None),
        (13., -1., 0., None),
        (19., -45., 135., Some(40.)),
    ]
    .map(|(x, y, angle, size_pt)| AtomMark {
        id: None,
        kind: MarkKind::LonePair,
        offset: Point::new(x, y),
        angle,
        size_pt,
    })
    .to_vec();

    let placed = charge_run(&doc, id, "−");
    assert!(
        placed.x < usual.x,
        "The charge should use the clear left slot beside the label: {placed:?}"
    );
}

fn assert_charge_clears_labels(doc: &Document, id: u64, text: &str) {
    let gap = doc.drawing_style.font_size() * 0.12;
    for (lo, hi) in charge_ink(doc, id, text) {
        for atom in doc.atoms.iter().filter(|a| a.id != id) {
            for (a, b) in atom_label_ink_boxes(atom, doc) {
                assert!(
                    hi.x <= a.x - gap + 0.002
                        || lo.x >= b.x + gap - 0.002
                        || hi.y <= a.y - gap + 0.002
                        || lo.y >= b.y + gap - 0.002,
                    "Charge crowds label {}",
                    atom.id
                );
            }
        }
    }
}

fn assert_charge_clears_bonds(doc: &Document, id: u64, text: &str) {
    let ink = charge_ink(doc, id, text);
    let mut without_charge = doc.clone();
    without_charge.atom_mut(id).unwrap().display.hide_charge = true;
    for primitive in primitives(&without_charge) {
        if let Primitive::Line(start, end, width) = primitive {
            let length = start.distance(end);
            let ux = (end.x - start.x) / length;
            let uy = (end.y - start.y) / length;
            assert_eq!(
                label_end(start, ux, uy, &ink, length, width * 0.5),
                start,
                "Charge crosses a bond from {start:?} to {end:?}"
            );
        }
    }
}

/// Issue #633: the usual superscript can crowd a ligand without hitting a shaft.
#[test]
fn square_planar_pd_charge_avoids_ligand_ink_and_keeps_clear_layouts() {
    let mut doc = Document::default();
    let pd = doc.add_atom("Pd", Point::default());
    for position in [
        Point::new(42., 0.),
        Point::new(0., 42.),
        Point::new(-42., 0.),
        Point::new(0., -42.),
    ] {
        let cl = doc.add_atom("Cl", position);
        doc.add_bond(pd, cl, 1, "plain");
    }
    doc.atom_mut(pd).unwrap().charge = -2;
    let old =
        atom_label_runs_with_charge_layout(doc.atom(pd).unwrap(), &doc, ChargeLayout::Unplaced);
    let old_charge = old
        .iter()
        .find_map(|run| match run {
            Primitive::Text { position, text, .. } if text == "2−" => Some(*position),
            _ => None,
        })
        .unwrap();
    let charge = charge_run(&doc, pd, "2−");
    assert_eq!(charge.x, old_charge.x);
    assert!(
        charge.y < old_charge.y,
        "Crowded charge must rise at the right"
    );
    assert_charge_clears_labels(&doc, pd, "2−");
    assert_charge_clears_bonds(&doc, pd, "2−");

    let ids = doc.all_ids();
    crate::editing::transform_about(&mut doc, &ids, Point::default(), 1.5, 45.);
    let core = label_ink_boxes(&old[..1]);
    let charge = label_ink_boxes(&old[1..]);
    let core_left = core.iter().map(|(lo, _)| lo.x).reduce(f32::min).unwrap();
    let core_right = core.iter().map(|(_, hi)| hi.x).reduce(f32::max).unwrap();
    let charge_left = charge.iter().map(|(lo, _)| lo.x).reduce(f32::min).unwrap();
    let charge_right = charge.iter().map(|(_, hi)| hi.x).reduce(f32::max).unwrap();
    // Before #633, the clear diagonal complex already used this centered,
    // raised slot because its upper-right shaft crosses the usual superscript.
    assert_eq!(
        charge_run(&doc, pd, "2−"),
        old_charge.offset(
            (core_left + core_right - charge_left - charge_right) * 0.5,
            -3. * doc.drawing_style.font_size() * 0.25
        ),
        "Clear diagonal complex changed its existing charge placement"
    );
    for hydrogens in [0, 4] {
        let mut doc = Document::default();
        let n = doc.add_atom("N", Point::default());
        let atom = doc.atom_mut(n).unwrap();
        atom.charge = 1;
        atom.explicit_h = hydrogens;
        atom.no_implicit = true;
        assert_eq!(
            format!("{:?}", atom_label_runs(doc.atom(n).unwrap(), &doc)),
            format!(
                "{:?}",
                atom_label_runs_with_charge_layout(
                    doc.atom(n).unwrap(),
                    &doc,
                    ChargeLayout::Unplaced
                )
            ),
            "Clear atom with {hydrogens} hydrogens moved its charge"
        );
    }
}

/// Issue #660: a raised nitro O− charge must still belong visually to the O.
#[test]
fn nitro_oxygen_charge_stays_nearer_its_own_ink_than_nitrogen() {
    for reflected in [false, true] {
        let mut doc = Document::default();
        let n = doc.add_atom("N", Point::default());
        let double_o = doc.add_atom("O", Point::new(0., -42.));
        let methyl = doc.add_atom("C", Point::new(42. * 3_f32.sqrt() * 0.5, 21.));
        let o = doc.add_atom("O", Point::new(-42. * 3_f32.sqrt() * 0.5, 21.));
        doc.add_bond(n, double_o, 2, "plain");
        doc.add_bond(n, methyl, 1, "plain");
        doc.add_bond(n, o, 1, "plain");
        doc.atom_mut(n).unwrap().charge = 1;
        doc.atom_mut(o).unwrap().charge = -1;
        if reflected {
            for atom in &mut doc.atoms {
                atom.position.x = -atom.position.x;
            }
        }
        let runs = atom_label_runs(doc.atom(o).unwrap(), &doc);
        let charge_ink = charge_ink(&doc, o, "−");
        let distance_to = |id| {
            let core = label_ink_boxes(&atom_label_runs_with_charge_layout(
                doc.atom(id).unwrap(),
                &doc,
                ChargeLayout::Omitted,
            ));
            charge_ink
                .iter()
                .flat_map(|(lo, hi)| {
                    core.iter().map(move |(a, b)| {
                        let dx = (a.x - hi.x).max(lo.x - b.x).max(0.);
                        let dy = (a.y - hi.y).max(lo.y - b.y).max(0.);
                        dx * dx + dy * dy
                    })
                })
                .fold(f32::INFINITY, f32::min)
        };
        assert!(
            distance_to(o) < distance_to(n),
            "O− charge is closer to N than its own O"
        );
        assert_charge_clears_bonds(&doc, o, "−");
        if reflected {
            assert_eq!(
                format!("{runs:?}"),
                format!(
                    "{:?}",
                    atom_label_runs_with_charge_layout(
                        doc.atom(o).unwrap(),
                        &doc,
                        ChargeLayout::Unplaced
                    )
                ),
                "Clear mirrored O− superscript moved"
            );
        }
    }
}

#[test]
fn moved_charge_and_automatic_radical_remain_one_superscript_cluster() {
    for charge_first in [false, true] {
        let mut doc = chelate(true);
        doc.drawing_style.charge_before_radical = charge_first;
        doc.atom_mut(1).unwrap().radical_electrons = 1;
        let old =
            atom_label_runs_with_charge_layout(doc.atom(1).unwrap(), &doc, ChargeLayout::Unplaced);
        let old_position = |label: &str| {
            old.iter()
                .find_map(|run| match run {
                    Primitive::Text { position, text, .. } if text == label => Some(*position),
                    _ => None,
                })
                .unwrap()
        };
        let charge = charge_run(&doc, 1, "3+");
        let radical = charge_run(&doc, 1, "•");
        let old_charge = old_position("3+");
        let old_radical = old_position("•");
        assert_ne!(charge, old_charge, "Obstructing charge should move");
        assert!((charge.x - old_charge.x - radical.x + old_radical.x).abs() < 0.002);
        assert!((charge.y - old_charge.y - radical.y + old_radical.y).abs() < 0.002);
        assert_contacts_painted(&doc, 2);
    }
}

#[test]
fn hidden_and_explicit_charge_radical_marks_keep_existing_placements() {
    for kind in [
        MarkKind::Charge,
        MarkKind::CircledCharge,
        MarkKind::RadicalIon,
    ] {
        let mut doc = chelate(true);
        let atom = doc.atom_mut(1).unwrap();
        atom.radical_electrons = 1;
        atom.marks.push(AtomMark {
            id: None,
            kind,
            offset: Point::new(-42., -28.),
            angle: 25.,
            size_pt: Some(9.),
        });
        let native = serde_json::to_vec(&doc).unwrap();
        assert_eq!(
            format!("{:?}", atom_label_runs(doc.atom(1).unwrap(), &doc)),
            format!(
                "{:?}",
                atom_label_runs_with_charge_layout(
                    doc.atom(1).unwrap(),
                    &doc,
                    ChargeLayout::Unplaced
                )
            )
        );
        primitives(&doc);
        assert_eq!(serde_json::to_vec(&doc).unwrap(), native);
    }
    let mut doc = chelate(true);
    doc.atom_mut(1).unwrap().display.hide_charge = true;
    assert_contacts_painted(&doc, 2);
    assert_eq!(doc.atom(1).unwrap().charge, 3);
    assert!(
        atom_label_runs(doc.atom(1).unwrap(), &doc)
            .iter()
            .all(|p| { !matches!(p, Primitive::Text { text, .. } if text == "3+") })
    );
}

#[test]
fn explicit_radical_keeps_its_user_offset_when_automatic_charge_moves() {
    let mut doc = chelate(true);
    let atom = doc.atom_mut(1).unwrap();
    atom.radical_electrons = 1;
    atom.marks.push(AtomMark {
        id: None,
        kind: MarkKind::Radical,
        offset: Point::new(-42., -28.),
        angle: 25.,
        size_pt: Some(9.),
    });
    let native = serde_json::to_vec(&doc).unwrap();
    let atom = doc.atom(1).unwrap();
    let expected = crate::scientific::styled_mark_parts(atom, &doc.drawing_style);
    let old_charge = atom_label_runs_with_charge_layout(atom, &doc, ChargeLayout::Unplaced)
        .into_iter()
        .find_map(|run| match run {
            Primitive::Text { position, text, .. } if text == "3+" => Some(position),
            _ => None,
        })
        .unwrap();
    assert_ne!(charge_run(&doc, 1, "3+"), old_charge);
    let rendered = primitives(&doc);
    for part in expected {
        assert!(rendered.iter().any(|p| {
            matches!(p, Primitive::Path { commands, style, filled }
                if *commands == part.commands && *style == part.style && *filled == part.filled)
        }));
    }
    assert!(
        atom_label_runs(atom, &doc)
            .iter()
            .all(|p| { !matches!(p, Primitive::Text { text, .. } if text == "•") })
    );
    assert_eq!(serde_json::to_vec(&doc).unwrap(), native);
    assert_contacts_painted(&doc, 2);
}

#[test]
fn core_covered_neighbors_still_reserve_their_visible_manual_marks() {
    let mut doc = chelate(true);
    let hydrogens: Vec<_> = doc.atoms.iter().map(|a| (a.id, a.label_h)).collect();
    let near = doc.add_atom("N", Point::new(1., 0.));
    doc.add_bond(1, near, 1, "plain");
    // Adding the test-only covered bond invalidates cached H counts; retain
    // the exact original chelate label geometry for this rendering check.
    for (id, label_h) in hydrogens {
        doc.atom_mut(id).unwrap().label_h = label_h;
    }
    let preferred = charge_run(&doc, 1, "3+");
    let charge_ink: Vec<_> = atom_label_runs(doc.atom(1).unwrap(), &doc)
        .into_iter()
        .filter(|p| matches!(p, Primitive::Text { text, .. } if text == "3+"))
        .collect();
    let (lo, hi) = label_ink_boxes(&charge_ink)[0];
    let blocked = Point::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5);
    let neighbor = doc.atom_mut(near).unwrap();
    neighbor.radical_electrons = 1;
    neighbor.marks.push(AtomMark {
        id: None,
        kind: MarkKind::Radical,
        offset: Point::new(
            blocked.x - neighbor.position.x,
            blocked.y - neighbor.position.y,
        ),
        angle: 0.,
        size_pt: Some(4.),
    });
    let native = serde_json::to_vec(&doc).unwrap();
    let parts = crate::scientific::styled_mark_parts(doc.atom(near).unwrap(), &doc.drawing_style);
    assert_eq!(parts.len(), 1, "The obstacle is an actual painted radical");
    assert_ne!(charge_run(&doc, 1, "3+"), preferred);
    let charge_ink: Vec<_> = atom_label_runs(doc.atom(1).unwrap(), &doc)
        .into_iter()
        .filter(|p| matches!(p, Primitive::Text { text, .. } if text == "3+"))
        .collect();
    let (mark_lo, mark_hi) = parts[0]
        .commands
        .iter()
        .flat_map(crate::graphics::PathCommand::iter_points)
        .map(|p| (p, p))
        .reduce(|(lo, hi), (a, b)| {
            (
                Point::new(lo.x.min(a.x), lo.y.min(a.y)),
                Point::new(hi.x.max(b.x), hi.y.max(b.y)),
            )
        })
        .unwrap();
    let pad = parts[0].style.width() * 0.5;
    for (lo, hi) in label_ink_boxes(&charge_ink) {
        assert!(
            hi.x <= mark_lo.x - pad
                || lo.x >= mark_hi.x + pad
                || hi.y <= mark_lo.y - pad
                || lo.y >= mark_hi.y + pad,
            "Charge still covers the fixed manual radical"
        );
    }
    let rendered = primitives(&doc);
    assert!(rendered.iter().any(|p| {
        matches!(p, Primitive::Path { commands, .. } if *commands == parts[0].commands)
    }));
    assert_contacts_painted(&doc, 2);
    assert_eq!(serde_json::to_vec(&doc).unwrap(), native);
}

#[test]
fn jointly_covered_endpoint_cores_keep_charge_clear_and_still_paint_both_heads() {
    let mut doc = chelate(true);
    let donor = doc.atom_mut(2).unwrap();
    donor.position.x *= 0.5;
    donor.position.y *= 0.5;
    let metal = doc.atom(1).unwrap();
    let donor = doc.atom(2).unwrap();
    let length = metal.position.distance(donor.position);
    let ux = (donor.position.x - metal.position.x) / length;
    let uy = (donor.position.y - metal.position.y) / length;
    let margin = doc.drawing_style.world(doc.drawing_style.margin_width_pt);
    let core = |atom| {
        label_ink_boxes(&atom_label_runs_with_charge_layout(
            atom,
            &doc,
            ChargeLayout::Omitted,
        ))
    };
    let metal_end = label_end(metal.position, ux, uy, &core(metal), length, margin);
    let donor_end = label_end(donor.position, -ux, -uy, &core(donor), length, margin);
    let metal_trim = (metal_end.x - metal.position.x) * ux + (metal_end.y - metal.position.y) * uy;
    let donor_trim = (donor.position.x - donor_end.x) * ux + (donor.position.y - donor_end.y) * uy;
    assert!(metal_trim < length - 0.1 && donor_trim < length - 0.1);
    assert!(length - metal_trim - donor_trim <= 0.1);
    assert_ne!(
        format!("{:?}", atom_label_runs(metal, &doc)),
        format!(
            "{:?}",
            atom_label_runs_with_charge_layout(metal, &doc, ChargeLayout::Unplaced)
        ),
        "The compressed donor label still crowds the usual charge"
    );
    let gap = doc.drawing_style.font_size() * 0.12;
    for (lo, hi) in charge_ink(&doc, metal.id, "3+") {
        for (a, b) in atom_label_ink_boxes(donor, &doc) {
            assert!(
                hi.x <= a.x - gap + 0.002
                    || lo.x >= b.x + gap - 0.002
                    || hi.y <= a.y - gap + 0.002
                    || lo.y >= b.y + gap - 0.002,
                "Charge crowds the compressed donor"
            );
        }
    }
    assert_charge_clears_bonds(&doc, metal.id, "3+");
    assert_eq!(
        primitives(&doc)
            .iter()
            .filter(|p| matches!(p, Primitive::Polygon(points) if points.len() == 3))
            .count(),
        2,
        "A covered contact still paints its head"
    );
}

#[test]
fn implicit_carbon_charge_stays_and_a_metal_charge_clears_a_covered_contact() {
    for element in ["C", "Co"] {
        let mut doc = Document::default();
        let center = doc.add_atom(element, Point::default());
        let neighbor = doc.add_atom("N", Point::new(3., -1.));
        doc.add_bond(neighbor, center, 5, "plain");
        doc.atom_mut(center).unwrap().charge = 3;
        if element == "C" {
            assert_eq!(
                format!("{:?}", atom_label_runs(doc.atom(center).unwrap(), &doc)),
                format!(
                    "{:?}",
                    atom_label_runs_with_charge_layout(
                        doc.atom(center).unwrap(),
                        &doc,
                        ChargeLayout::Unplaced
                    )
                )
            );
        } else {
            // Clear of the donor label that covers the contact.
            assert_charge_clears_labels(&doc, center, "3+");
        }
        assert_eq!(
            primitives(&doc)
                .iter()
                .filter(|p| matches!(p, Primitive::Polygon(points) if points.len() == 3))
                .count(),
            1,
            "A covered contact still paints its head"
        );
        assert!(
            bond_segment(&doc, &doc.bonds[0], None).is_some(),
            "and its head can be picked"
        );
    }
}

fn charge_center(doc: &Document) -> Point {
    let ink = charge_ink(doc, 1, "3+");
    let lo = ink
        .iter()
        .map(|b| b.0)
        .reduce(|a, b| Point::new(a.x.min(b.x), a.y.min(b.y)));
    let hi = ink
        .iter()
        .map(|b| b.1)
        .reduce(|a, b| Point::new(a.x.max(b.x), a.y.max(b.y)));
    let (lo, hi) = (lo.unwrap(), hi.unwrap());
    Point::new((lo.x + hi.x) * 0.5, (lo.y + hi.y) * 0.5)
}

/// Co3+ with N donors at these angles (degrees), one bond length away.
fn metal_with_donors(degrees: &[f32]) -> Document {
    let mut doc = Document::default();
    let co = doc.add_atom("Co", Point::default());
    doc.atom_mut(co).unwrap().charge = 3;
    for angle in degrees {
        let (sin, cos) = angle.to_radians().sin_cos();
        let n = doc.add_atom("N", Point::new(42. * cos, 42. * sin));
        doc.add_bond(n, co, 5, "plain");
    }
    doc
}

/// Issue #246: a metal's automatic charge sits in a gap between its contacts,
/// on the right ("Co3+") whenever a right-hand gap has room, clear of every
/// shaft and label.
#[test]
fn metal_charge_prefers_a_right_hand_gap_between_contacts() {
    let ce40: Document = serde_json::from_str(CE40).unwrap();
    // The widest gap (180°) opens left; the 120° gap on the right still fits.
    let right = metal_with_donors(&[30., 90., 270.]);
    for (name, doc) in [
        ("two-contact chelate", chelate(true)),
        ("six-contact native", chelate(false)),
        ("six-contact ce40", ce40),
        ("left widest", right),
    ] {
        let center = charge_center(&doc);
        assert!(
            center.x > doc.atom(1).unwrap().position.x,
            "{name}: 3+ at {center:?} is not right of Co"
        );
        assert_charge_clears_bonds(&doc, 1, "3+");
        assert_charge_clears_labels(&doc, 1, "3+");
    }
    // Only 30° gaps open to the right: the charge takes the wide left gap.
    let left = metal_with_donors(&[-30., 0., 30.]);
    assert!(charge_center(&left).x < 0.);
    assert_charge_clears_bonds(&left, 1, "3+");
    assert_charge_clears_labels(&left, 1, "3+");
}

/// Issue #337: unjoined en donors around Co³⁺ keep their automatic H₂ clear
/// of the metal's 3+ and of each other; a manual side is still honored.
#[test]
fn automatic_hydrogens_avoid_nearby_unbonded_labels_and_charges() {
    let mut doc: Document = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/coordination/co-en3-before.rsk"
    ))
    .unwrap();
    // Only the H and count ink moves; the element symbols and the metal's
    // charge stay where they are, and their spacing depends on the font.
    let hydrogen_ink = |doc: &Document, id: u64| {
        let runs: Vec<_> = atom_label_runs(doc.atom(id).unwrap(), doc)
            .into_iter()
            .filter(|run| {
                matches!(run, Primitive::Text { text, .. }
                    if text == "H" || text.chars().all(|c| c.is_ascii_digit()))
            })
            .collect();
        label_ink_boxes(&runs)
    };
    for a in &doc.atoms {
        for b in doc.atoms.iter().filter(|b| b.id != a.id) {
            let other = atom_label_ink_boxes(b, &doc);
            assert!(
                !hydrogen_ink(&doc, a.id).iter().any(|(lo, hi)| {
                    other
                        .iter()
                        .any(|(p, q)| hi.x > p.x && lo.x < q.x && hi.y > p.y && lo.y < q.y)
                }),
                "Hydrogens of {} meet label {}",
                a.id,
                b.id
            );
        }
    }
    // The upper-right NH₂ (atom 2) stacks its H₂ above rather than toward Co.
    let n = charge_run(&doc, 2, "N");
    let h = charge_run(&doc, 2, "H");
    assert!(h.y < n.y && (h.x - n.x).abs() < 0.1, "N {n:?}, H {h:?}");
    doc.atom_mut(2).unwrap().display.hydrogen_position = HydrogenPosition::Left;
    assert!(charge_run(&doc, 2, "H").x < n.x);
}

/// A replacement side must not put the hydrogens across an unrelated bond.
#[test]
fn automatic_hydrogen_replacement_side_avoids_nearby_bonds() {
    let mut doc = Document::default();
    let n = doc.add_atom("N", Point::new(0., 0.));
    let c = doc.add_atom("C", Point::new(60., 0.));
    doc.add_bond(n, c, 1, "plain");
    doc.atom_mut(n).unwrap().label_h = 2;
    // A free O label blocks the usual left-hand H2.
    doc.add_atom("O", Point::new(-35., 0.));
    let (n_text, h) = (charge_run(&doc, n, "N"), charge_run(&doc, n, "H"));
    assert!(h.y < n_text.y && (h.x - n_text.x).abs() < 0.1);
    // An unrelated shaft above the N leaves only the lower side clear, even
    // though both of its ends lie far away.
    let left = doc.add_atom("C", Point::new(-400., -25.));
    let right = doc.add_atom("C", Point::new(400., -25.));
    doc.add_bond(left, right, 1, "plain");
    // Editing bonds clears computed hydrogen counts.
    doc.atom_mut(n).unwrap().label_h = 2;
    let h = charge_run(&doc, n, "H");
    assert!(h.y > n_text.y && (h.x - n_text.x).abs() < 0.1);
}

/// A replacement side must not cover an explicit mark on the atom.
#[test]
fn automatic_hydrogen_replacement_side_avoids_atom_marks() {
    let mut doc = Document::default();
    let n = doc.add_atom("N", Point::new(0., 0.));
    let c = doc.add_atom("C", Point::new(60., 0.));
    doc.add_bond(n, c, 1, "plain");
    doc.add_atom("O", Point::new(-35., 0.));
    let atom = doc.atom_mut(n).unwrap();
    atom.label_h = 2;
    atom.marks.push(AtomMark {
        id: None,
        kind: MarkKind::LonePairBar,
        offset: Point::new(0., -28.),
        angle: 0.,
        size_pt: None,
    });
    let (n_text, h) = (charge_run(&doc, n, "N"), charge_run(&doc, n, "H"));
    assert!(h.y > n_text.y && (h.x - n_text.x).abs() < 0.1);
}

/// Marks on atoms hidden in a collapsed abbreviation are not drawn, so they
/// must not block a replacement side.
#[test]
fn automatic_hydrogen_replacement_side_ignores_hidden_marks() {
    let mut doc = Document::default();
    let n = doc.add_atom("N", Point::new(0., 0.));
    let c = doc.add_atom("C", Point::new(60., 0.));
    doc.add_bond(n, c, 1, "plain");
    doc.add_atom("O", Point::new(-35., 0.));
    let anchor = doc.add_atom("C", Point::new(400., 0.));
    let hidden = doc.add_atom("C", Point::new(0., -28.));
    doc.add_bond(anchor, hidden, 1, "plain");
    doc.atom_mut(hidden).unwrap().marks.push(AtomMark {
        id: None,
        kind: MarkKind::LonePairBar,
        offset: Point::default(),
        angle: 0.,
        size_pt: None,
    });
    doc.abbreviations.push(
        serde_json::from_value(serde_json::json!({
            "label": "Me",
            "anchor": anchor,
            "members": [anchor, hidden],
        }))
        .unwrap(),
    );
    doc.atom_mut(n).unwrap().label_h = 2;
    let (n_text, h) = (charge_run(&doc, n, "N"), charge_run(&doc, n, "H"));
    assert!(h.y < n_text.y && (h.x - n_text.x).abs() < 0.1);
}

/// The outer stroke of a multiple bond blocks a replacement side even when
/// its center line clears the hydrogens, at the rail offsets actually drawn.
#[test]
fn automatic_hydrogen_replacement_side_avoids_outer_bond_strokes() {
    use crate::bonds::DoublePosition;
    let mut doc = Document::default();
    let n = doc.add_atom("N", Point::new(0., 0.));
    let c = doc.add_atom("C", Point::new(60., 0.));
    doc.add_bond(n, c, 1, "plain");
    doc.atom_mut(n).unwrap().label_h = 2;
    doc.add_atom("O", Point::new(-35., 0.));
    let label = atom_label_runs(doc.atom(n).unwrap(), &doc);
    let size = doc.drawing_style.font_size();
    let top = label_ink_boxes(&label[1..])
        .iter()
        .map(|(lo, _)| lo.y)
        .fold(f32::INFINITY, f32::min);
    let style = &doc.drawing_style;
    let spacing = style.bond_length_world * style.bond_spacing_ratio;
    // A centered double bond's rails (half a spacing out) clear the padded
    // hydrogen ink; a rail a full spacing toward it does not.
    let y = top - size * 0.12 - spacing * 0.5 - style.line_width();
    let left = doc.add_atom("C", Point::new(-40., y));
    let right = doc.add_atom("C", Point::new(40., y));
    let above = |doc: &mut Document, order, position| {
        doc.bonds.retain(|b| b.a != left);
        doc.add_bond(left, right, order, "plain");
        doc.bonds.last_mut().unwrap().double_position = position;
        doc.atom_mut(n).unwrap().label_h = 2;
        charge_run(doc, n, "H").y < charge_run(doc, n, "N").y
    };
    assert!(above(&mut doc, 1, DoublePosition::Auto));
    assert!(above(&mut doc, 2, DoublePosition::Center));
    assert!(above(&mut doc, 2, DoublePosition::Auto));
    assert!(!above(&mut doc, 3, DoublePosition::Auto));
    // Exactly one side puts the second rail toward the hydrogens.
    assert_ne!(
        above(&mut doc, 2, DoublePosition::Left),
        above(&mut doc, 2, DoublePosition::Right)
    );
}

/// A wavy double bond's two strokes cross, so near its ends they reach both
/// sides whatever its double position says.
#[test]
fn automatic_hydrogen_replacement_side_avoids_crossed_wavy_double_bonds() {
    use crate::bonds::DoublePosition;
    let mut doc = Document::default();
    let n = doc.add_atom("N", Point::new(0., 0.));
    let c = doc.add_atom("C", Point::new(60., 0.));
    doc.add_bond(n, c, 1, "plain");
    doc.atom_mut(n).unwrap().label_h = 2;
    doc.add_atom("O", Point::new(-35., 0.));
    let label = atom_label_runs(doc.atom(n).unwrap(), &doc);
    let size = doc.drawing_style.font_size();
    let top = label_ink_boxes(&label[1..])
        .iter()
        .map(|(lo, _)| lo.y)
        .fold(f32::INFINITY, f32::min);
    let style = &doc.drawing_style;
    let spacing = style.bond_length_world * style.bond_spacing_ratio;
    // The center line, and a rail on the far side, clear the hydrogens; the
    // crossing stroke's end above the N does not.
    let y = top - size * 0.12 - spacing * 0.25;
    let start = doc.add_atom("C", Point::new(0., y));
    let end = doc.add_atom("C", Point::new(80., y));
    for position in [DoublePosition::Left, DoublePosition::Right] {
        doc.bonds.retain(|b| b.a != start);
        doc.add_bond(start, end, 2, "wavy");
        doc.bonds.last_mut().unwrap().double_position = position;
        doc.atom_mut(n).unwrap().label_h = 2;
        let (n_text, h) = (charge_run(&doc, n, "N"), charge_run(&doc, n, "H"));
        assert!(h.y > n_text.y, "{position:?}");
    }
}
