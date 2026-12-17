use super::*;
use crate::{
    atom_labels::Carbons,
    atom_text::{self, Mode},
    document::{AtomStereo, Point},
    editing::duplicate,
};

fn key(doc: &Document) -> String {
    let ids = doc.atoms.iter().map(|a| a.id).collect::<Vec<_>>();
    identity(doc, &ids).unwrap()
}

fn pair(left: &str, right: &str, order: u8) -> (Document, u64, u64) {
    let mut doc = Document::default();
    let a = doc.add_atom(left, Point::default());
    let b = doc.add_atom(right, Point::new(30., 0.));
    doc.add_bond(a, b, order, "plain");
    (doc, a, b)
}

#[test]
fn matcher_reuses_copies_but_checks_membership_even_after_a_hit() {
    let (mut doc, c, o) = pair("C", "O", 1);
    let copy = duplicate(&mut doc, &[c, o], Point::new(100., 0.));
    doc.atom_mut(copy[0]).unwrap().map_num = 42;
    let mut matcher = Matcher::new(&doc);
    let original = matcher.key(&[c, o]).unwrap();
    // Tag the graph entry to distinguish reuse from computing the same key twice.
    *matcher.repeated.values_mut().next().unwrap() = "cached".into();
    assert_eq!(matcher.key(&copy).unwrap(), "cached");
    assert_eq!(matcher.key(&[o, c]).unwrap(), original);
    let [a, b] = [copy[0], copy[1]];
    for invalid in [vec![a], vec![a, a], vec![a, o], vec![a, b, c]] {
        assert!(matcher.key(&invalid).is_err());
    }
}

#[test]
fn matcher_distinguishes_isotopes_charges_and_dative_direction() {
    let (mut doc, c, o) = pair("C", "O", 1);
    let heavy = duplicate(&mut doc, &[c, o], Point::new(100., 0.));
    let anion = duplicate(&mut doc, &[c, o], Point::new(200., 0.));
    let unknown = duplicate(&mut doc, &[c, o], Point::new(300., 0.));
    doc.atom_mut(heavy[1]).unwrap().isotope = 18;
    doc.atom_mut(anion[1]).unwrap().charge = -1;
    doc.bonds.last_mut().unwrap().display = "wavy".into();
    let mut matcher = Matcher::new(&doc);
    let ordinary = matcher.key(&[c, o]).unwrap();
    assert_ne!(matcher.key(&heavy).unwrap(), ordinary);
    assert_ne!(matcher.key(&anion).unwrap(), ordinary);
    assert!(matcher.key(&unknown).is_err());

    let (mut doc, n, b) = pair("N", "B", DATIVE);
    let reversed = duplicate(&mut doc, &[n, b], Point::new(100., 0.));
    doc.bonds[1].reverse();
    let mut matcher = Matcher::new(&doc);
    assert_ne!(
        matcher.key(&[n, b]).unwrap(),
        matcher.key(&reversed).unwrap()
    );
}

#[test]
fn matcher_checks_source_restrictions_before_reusing_a_plain_graph() {
    let (mut doc, a, b) = pair("C", "C", 1);
    let c = doc.add_atom("C", Point::new(60., 0.));
    doc.add_bond(b, c, 1, "plain");
    let ordinary = [a, b, c];
    let generic = duplicate(&mut doc, &ordinary, Point::new(100., 0.));
    let inferred = duplicate(&mut doc, &ordinary, Point::new(200., 0.));
    doc.generic.links.push(crate::generic::LinkNode {
        atom: generic[1],
        min: 1,
        max: 3,
    });
    doc.bonds.last_mut().unwrap().distance_derived = true;
    doc.require_version(crate::document::DISTANCE_BONDS);
    doc.validate().unwrap();
    let mut matcher = Matcher::new(&doc);
    assert!(matcher.key(&ordinary).is_ok());
    assert!(matcher.key(&generic).is_err());
    assert!(matcher.key(&inferred).is_err());
}

#[test]
fn displayed_typed_and_drawn_hydrogens_match_across_drawings() {
    let (mut doc, c, o) = pair("C", "O", 1);
    let expected = key(&doc);
    assert!(expected.starts_with(IDENTITY_PREFIX));
    doc.atoms[0].display.carbons = Some(Carbons::All);
    doc.atoms[0].display.hydrogens = Some(true);
    doc.atoms[1].display.hydrogens = Some(false);
    assert_eq!(key(&doc), expected);
    let typed = atom_text::apply(&doc, c, "CH3", Mode::Auto).unwrap();
    let typed = atom_text::apply(&typed, o, "OH", Mode::Auto).unwrap();
    assert_eq!(typed.atom(c).unwrap().explicit_h, 3);
    assert_eq!(typed.atom(o).unwrap().explicit_h, 1);
    assert_eq!(key(&typed), expected);

    let mut drawn = Document::default();
    let unrelated = drawn.add_atom("Br", Point::default());
    let o = drawn.add_atom("O", Point::new(100., 100.));
    let c = drawn.add_atom("C", Point::new(100., 130.));
    drawn.add_bond(o, c, 1, "plain");
    drawn.atom_mut(c).unwrap().map_num = 42;
    let h = drawn.add_atom("H", Point::new(70., 100.));
    drawn.add_bond(o, h, 1, "plain");
    assert_eq!(identity(&drawn, &[h, c, o]).unwrap(), expected);
    drawn.atoms.retain(|a| a.id != unrelated);
    for (x, y) in [(70., 130.), (100., 160.), (130., 130.)] {
        let hydrogen = drawn.add_atom("H", Point::new(x, y));
        drawn.add_bond(c, hydrogen, 1, "plain");
    }
    let restored = Document::from_native_file(&drawn.file_json().unwrap()).unwrap();
    assert_eq!(key(&restored), expected);
    drawn.atom_mut(h).unwrap().isotope = 2;
    assert_ne!(key(&drawn), expected);
}

#[test]
fn aromatic_and_kekule_ring_match_in_any_order() {
    let mut doc = Document::default();
    let ring = (0..6)
        .map(|i| {
            let angle = i as f32 * std::f32::consts::FRAC_PI_3;
            doc.add_atom("C", Point::new(30. * angle.cos(), 30. * angle.sin()))
        })
        .collect::<Vec<_>>();
    for i in 0..6 {
        doc.add_bond(ring[i], ring[(i + 1) % 6], 1 + (i % 2) as u8, "plain");
    }
    let expected = key(&doc);
    for b in &mut doc.bonds {
        b.order = 4;
        b.reverse();
    }
    doc.bonds.reverse();
    doc.atoms.rotate_left(3);
    assert_eq!(key(&doc), expected);
}

#[test]
fn element_isotope_charge_and_bond_type_survive() {
    let (doc, _, o) = pair("C", "O", 1);
    let expected = key(&doc);
    assert_ne!(key(&pair("C", "N", 1).0), expected);
    assert_ne!(key(&pair("C", "O", 2).0), expected);
    let mut changed = doc.clone();
    changed.atom_mut(o).unwrap().isotope = 18;
    assert_ne!(key(&changed), expected);
    let mut changed = doc;
    changed.atom_mut(o).unwrap().charge = -1;
    assert_ne!(key(&changed), expected);

    let (mut complex, _, _) = pair("N", "B", DATIVE);
    let forward = key(&complex);
    assert_ne!(forward, key(&pair("N", "B", 1).0));
    complex.atoms.reverse();
    complex.bonds[0].display = "dashed".into();
    assert_eq!(key(&complex), forward);
    complex.bonds[0].reverse();
    assert_ne!(key(&complex), forward);
}

#[test]
fn configurations_survive_permutation_and_unknown_is_not_unspecified() {
    let mut doc = Document::default();
    let center = doc.add_atom("C", Point::default());
    let mut neighbors = Vec::new();
    for (symbol, x, y) in [
        ("F", 30., 0.),
        ("Cl", 0., 30.),
        ("Br", -30., 0.),
        ("I", 0., -30.),
    ] {
        let id = doc.add_atom(symbol, Point::new(x, y));
        doc.add_bond(center, id, 1, "plain");
        neighbors.push(id);
    }
    let unspecified = key(&doc);
    doc.atom_mut(center).unwrap().stereo = Some(AtomStereo {
        winding: "cw".into(),
        neighbors,
    });
    let right = key(&doc);
    assert_ne!(unspecified, right);
    doc.atoms.reverse();
    doc.bonds.swap(0, 1);
    assert_eq!(key(&doc), right);
    doc.atom_mut(center)
        .unwrap()
        .stereo
        .as_mut()
        .unwrap()
        .winding = "ccw".into();
    assert_ne!(key(&doc), right);
    doc.atom_mut(center).unwrap().stereo = None;
    doc.bonds[0].display = "wavy".into();
    assert!(identity(&doc, &molecule_names::component(&doc, center)).is_err());

    let (mut alkene, a, b) = pair("C", "C", 2);
    let f = alkene.add_atom("F", Point::new(-15., 25.));
    let cl = alkene.add_atom("Cl", Point::new(45., 25.));
    alkene.add_bond(a, f, 1, "plain");
    alkene.add_bond(b, cl, 1, "plain");
    let same_side = key(&alkene);
    alkene.atom_mut(cl).unwrap().position.y = -25.;
    assert_ne!(key(&alkene), same_side);

    let opposite = [a, b, f, cl];
    let copy = duplicate(&mut alkene, &opposite, Point::new(100., 0.));
    alkene.atom_mut(copy[3]).unwrap().position.y = 25.;
    let mut matcher = Matcher::new(&alkene);
    assert_ne!(matcher.key(&opposite).unwrap(), same_side);
    assert_eq!(matcher.key(&copy).unwrap(), same_side);
}

#[test]
fn partial_duplicate_disconnected_and_unsupported_graphs_have_no_key() {
    let (mut doc, a, b) = pair("C", "C", 1);
    let dummy = doc.add_atom("*", Point::new(100., 0.));
    for ids in [
        vec![],
        vec![a],
        vec![a, a],
        vec![a, b, dummy],
        vec![dummy],
        vec![a; molecule_names::MAX_NAMING_ATOMS + 1],
    ] {
        assert!(identity(&doc, &ids).is_err());
    }
    doc.bonds[0].distance_derived = true;
    assert!(identity(&doc, &[a, b]).is_err());
}

#[test]
fn ring_centre_contact_is_not_a_free_ligand() {
    let mut doc = Document::default();
    let ring = (0..6)
        .map(|i| {
            let t = i as f32 * std::f32::consts::FRAC_PI_3;
            doc.add_atom("C", Point::new(28. * t.cos(), 28. * t.sin()))
        })
        .collect::<Vec<_>>();
    for i in 0..6 {
        doc.add_bond(ring[i], ring[(i + 1) % 6], 4, "plain");
    }
    let free = key(&doc);
    let center = crate::projection::add_centroid(&mut doc, &ring).unwrap();
    assert_eq!(identity(&doc, &ring).unwrap(), free);
    let metal = doc.add_atom("Fe", Point::new(0., 60.));
    doc.add_bond(center, metal, DATIVE, "plain");
    assert!(identity(&doc, &ring).is_err());
    assert!(identity(&doc, &[center, metal]).is_err());
    let isolated = doc.add_atom("O", Point::new(80., 60.));
    assert!(identity(&doc, &[isolated]).is_ok());
}

#[test]
fn equivalent_dative_endpoints_and_repeated_ligands_match_after_redraw() {
    // Identical elements without implicit hydrogens otherwise tie in
    // canonical ranking despite the opposite roles of the two endpoints.
    let (mut pair_doc, _, _) = pair("Pt", "Pt", DATIVE);
    let expected = key(&pair_doc);
    pair_doc.atoms.reverse();
    assert_eq!(key(&pair_doc), expected);

    let (mut doc, p, lu) = pair("P", "Lu", DATIVE);
    for y in [-30., 0., 30.] {
        let c = doc.add_atom("C", Point::new(-30., y));
        doc.add_bond(c, p, 1, "plain");
        let o = doc.add_atom("O", Point::new(60., y));
        let r = doc.add_atom("C", Point::new(90., y));
        doc.add_bond(lu, o, 1, "plain");
        doc.add_bond(r, o, 1, "plain");
    }
    let expected = key(&doc);
    doc.bonds[0].display = "dashed".into();
    doc.bonds.reverse();
    doc.atoms.reverse();
    for atom in &mut doc.atoms {
        atom.position = Point::new(120. - atom.position.y, 80. + atom.position.x);
    }
    for bond in &mut doc.bonds {
        if !bond.is_dative() {
            bond.reverse();
        }
    }
    assert_eq!(key(&doc), expected);
    doc.add_bond(p, lu, 1, "plain");
    let ids = molecule_names::component(&doc, lu);
    assert_ne!(identity(&doc, &ids).as_ref().ok(), Some(&expected));
}

#[test]
fn wedged_enantiomers_survive_redraw_but_invalid_marks_do_not_match() {
    let (mut doc, center, _) = pair("C", "F", 1);
    for (symbol, y) in [("Cl", -24.), ("Br", 24.)] {
        let id = doc.add_atom(symbol, Point::new(-14., y));
        doc.add_bond(center, id, 1, "plain");
    }
    doc.bonds[0].display = "wedge".into();
    let expected = key(&doc);
    doc.bonds[0].display = "hash".into();
    assert_ne!(key(&doc), expected);
    for a in &mut doc.atoms {
        a.position.y = -a.position.y;
    }
    doc.atoms.reverse();
    assert_eq!(key(&doc), expected);
    let ids = molecule_names::component(&doc, center);
    doc.bonds[1].display = "wedge".into();
    assert!(identity(&doc, &ids).is_err());
    doc.bonds[1].display = "plain".into();
    doc.bonds[0].reverse();
    assert!(identity(&doc, &ids).is_err());
}

#[test]
fn axial_and_alkene_configurations_cannot_collapse() {
    use crate::chemistry::document::{allene_tests::pentadiene, atrop_tests::binol};
    assert_ne!(key(&binol("wedge")), key(&binol("hash")));
    let mut ambiguous = pentadiene("wedge");
    ambiguous.bonds[3].display = "hash".into();
    assert!(identity(&ambiguous, &molecule_names::component(&ambiguous, 1)).is_err());

    let (mut doc, a, b) = pair("C", "C", 2);
    let f = doc.add_atom("F", Point::new(-15., 25.));
    let cl = doc.add_atom("Cl", Point::new(45., -25.));
    doc.add_bond(a, f, 1, "plain");
    doc.add_bond(b, cl, 1, "plain");
    let trans = key(&doc);
    doc.atoms.reverse();
    for bond in &mut doc.bonds {
        bond.reverse();
    }
    doc.bonds.swap(1, 2);
    assert_eq!(key(&doc), trans);
    doc.bonds[0].stereo_authoritative = true;
    doc.bonds[0].stereo = Some("e".into());
    doc.bonds[0].stereo_atoms = vec![cl, f];
    doc.atom_mut(cl).unwrap().position.y = 25.;
    assert_eq!(key(&doc), trans);
    doc.bonds[0].stereo = Some("z".into());
    assert_ne!(key(&doc), trans);

    doc.bonds[0].stereo = Some("unrecognized".into());
    assert!(identity(&doc, &molecule_names::component(&doc, a)).is_err());

    let pt = doc.add_atom("Pt", Point::new(-15., -25.));
    doc.add_bond(pt, a, DATIVE, "plain");
    doc.bonds[0].stereo_authoritative = true;
    doc.bonds[0].stereo = Some("z".into());
    doc.bonds[0].stereo_atoms = vec![cl, f];
    assert!(identity(&doc, &molecule_names::component(&doc, a)).is_err());
}

#[test]
fn keto_and_enol_forms_do_not_share_a_label() {
    let draw = |carbon_order, oxygen_order| {
        let (mut doc, _, second) = pair("C", "C", carbon_order);
        let oxygen = doc.add_atom("O", Point::new(45., 26.));
        doc.add_bond(second, oxygen, oxygen_order, "plain");
        key(&doc)
    };
    assert_ne!(draw(1, 2), draw(2, 1));
}
