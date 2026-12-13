use super::*;
use crate::engine::{LocalEngine, Request};

fn ethane() -> (Document, u64, u64) {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("C", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    (doc, a, b)
}

#[test]
fn case_sensitive_groups_contain_real_atoms() -> Result<(), String> {
    let (doc, _, target) = ethane();
    for (key, label, carbons, oxygens) in [
        ("m", "Me", 1, 0),
        ("e", "Et", 2, 0),
        ("O", "OMe", 1, 1),
        ("A", "Ac", 2, 1),
        ("E", "CO2Me", 2, 2),
        ("F", "CF3", 1, 0),
        ("y", "Boc", 5, 2),
        ("H", "Cbz", 8, 2),
        ("Q", "Fmoc", 15, 2),
        ("N", "NO2", 0, 2),
        ("P", "Ph", 6, 0),
    ] {
        let (candidate, _) = atom_edit(&doc, target, key, 42.).ok_or("Unmapped group")??;
        let group = candidate
            .abbreviation(target)
            .ok_or("Missing real abbreviation")?;
        assert_eq!(group.label, label);
        let count = |element| {
            candidate
                .atoms
                .iter()
                .filter(|a| group.members.contains(&a.id) && a.element == element)
                .count()
        };
        assert_eq!(count("C"), carbons, "{key}: carbon count");
        assert_eq!(count("O"), oxygens, "{key}: oxygen count");
        candidate.validate()?;
    }
    for (key, expected) in [
        ("c", "C"),
        ("C", "Cl"),
        ("n", "N"),
        ("o", "O"),
        ("b", "Br"),
        ("B", "B"),
        ("s", "S"),
        ("S", "Si"),
    ] {
        let (candidate, _) = atom_edit(&doc, target, key, 42.).ok_or("Unmapped element")??;
        assert_eq!(
            candidate.atom(target).ok_or("Missing atom")?.element,
            expected
        );
        assert!(candidate.abbreviations.is_empty());
    }
    Ok(())
}

#[tokio::test]
async fn carbonyl_hotkey_produces_acetone_and_a_secondary_ketone() -> Result<(), String> {
    let (doc, _, end) = ethane();
    let (acetone, _) = atom_edit(&doc, end, "2", 42.).ok_or("Missing shortcut")??;
    assert_eq!(acetone.atoms.len(), 4);
    assert_eq!(acetone.bonds.iter().filter(|b| b.order == 2).count(), 1);
    let engine = LocalEngine::default();
    let analysis = engine
        .request(Request::molecule("analyze", acetone))
        .await?
        .analysis
        .ok_or("Missing analysis")?;
    assert_eq!(analysis.formula, "C3H6O");
    let mut propane = doc.clone();
    let next = propane.add_atom("C", Point::new(63., 36.373));
    propane.add_bond(end, next, 1, "plain");
    let (ketone, _) = atom_edit(&propane, end, "2", 42.).ok_or("Missing shortcut")??;
    assert_eq!(ketone.atoms.len(), 4);
    assert_eq!(
        engine
            .request(Request::molecule("analyze", ketone))
            .await?
            .analysis
            .ok_or("Missing analysis")?
            .formula,
        "C3H6O"
    );
    assert_eq!(doc.atoms.len(), 2);
    let (branched, _) = atom_edit(&doc, end, "K", 42.).ok_or("Missing tert-butyl")??;
    assert_eq!(branched.atoms.len(), 5);
    assert_eq!(
        engine
            .request(Request::molecule("analyze", branched))
            .await?
            .analysis
            .ok_or("Missing analysis")?
            .formula,
        "C5H12"
    );
    Ok(())
}

#[test]
fn growth_respects_bond_length_and_focus_and_rejects_overvalence() -> Result<(), String> {
    let (doc, _, end) = ethane();
    for key in [",", "0", "1", "4", "5", "8", "z"] {
        let (candidate, focus) = atom_edit(&doc, end, key, 60.).ok_or("Missing growth")??;
        let new = candidate.atoms.last().ok_or("Missing new atom")?;
        let start = candidate.atom(end).ok_or("Missing start")?;
        assert!((start.position.distance(new.position) - 60.).abs() < 0.001);
        assert_eq!(focus, if key == "," { end } else { new.id });
        candidate.validate()?;
    }
    let (candidate, focus) = atom_edit(&doc, end, "z", 42.).ok_or("Missing alkyne")??;
    for key in ["0", "1"] {
        let (extended, tip) =
            atom_edit(&candidate, focus, key, 42.).ok_or("Missing continuation")??;
        assert_eq!(extended.atoms.len(), 4);
        let distance = extended
            .atom(end)
            .unwrap()
            .position
            .distance(extended.atom(tip).unwrap().position);
        assert!(
            (distance - 84.).abs() < 0.001,
            "keep the alkyne linear for {key}"
        );
    }
    // An alkyne carbon already has valence 4 at the original endpoint.
    assert!(
        atom_edit(&candidate, end, "1", 42.)
            .ok_or("Missing growth")?
            .is_err()
    );
    Ok(())
}

#[test]
fn only_zero_at_secondary_or_tertiary_carbon_extends_one_bond() -> Result<(), String> {
    for (element, neighbors, long) in [
        ("C", &["C"][..], false),
        ("C", &["C", "O"], false),
        ("N", &["C", "C"], false),
        ("C", &["C", "C"], true),
        ("C", &["C", "C", "C"], true),
    ] {
        let mut doc = Document::default();
        let origin = doc.add_atom(element, Point::default());
        for (i, neighbor) in neighbors.iter().enumerate() {
            let angle = i as f32 * std::f32::consts::TAU / 3.;
            let other = doc.add_atom(neighbor, Point::new(36. * angle.cos(), 36. * angle.sin()));
            doc.add_bond(origin, other, 1, "plain");
        }
        for key in ["0", "1", ","] {
            let (grown, focus) = atom_edit(&doc, origin, key, 36.).unwrap()?;
            let tip = grown.atoms.last().unwrap();
            let expected = if long && key == "0" { 63. } else { 36. };
            assert!((tip.position.distance(Point::default()) - expected).abs() < 0.001);
            assert_eq!(focus, if key == "," { origin } else { tip.id });
            let (next, end) = atom_edit(&grown, tip.id, "1", 36.).unwrap()?;
            assert!((next.atom(end).unwrap().position.distance(tip.position) - 36.).abs() < 0.001);
        }
    }
    Ok(())
}

#[test]
fn crown_ether_closes_at_the_configured_bond_length() -> Result<(), String> {
    for length in [18., 42., 60.] {
        let mut doc = Document::default();
        let home = doc.add_atom("C", Point::new(137., -83.));
        let mut id = home;
        for key in ["0", "o", "1", "1"].into_iter().cycle().take(24) {
            (doc, id) =
                atom_edit_from(&doc, id, key, length, Some(home)).ok_or("Missing step")??;
        }
        assert_eq!(id, home);
        assert_eq!((doc.atoms.len(), doc.bonds.len()), (18, 18));
    }
    Ok(())
}

#[test]
fn growth_at_silicon_and_boron_ring_atoms_with_implicit_hydrogens() -> Result<(), String> {
    let mut doc = Document::default();
    let id = editing::ring(&mut doc, Point::default(), 6, false, 5.)[0];
    for element in ["Si", "B"] {
        doc.atom_mut(id).ok_or("Missing ring atom")?.element = element.into();
        for key in ["1", "0"] {
            let (candidate, focus) = atom_edit(&doc, id, key, 42.).ok_or("Missing growth")??;
            assert_eq!(Some(focus), candidate.atoms.last().map(|a| a.id));
            assert_eq!(
                candidate.atoms.len(),
                doc.atoms.len() + 1,
                "{element}, {key}"
            );
            let new = candidate.atoms.last().ok_or("Missing new atom")?;
            let bond = candidate.bonds.last().ok_or("Missing new bond")?;
            assert_eq!(
                (bond.a, bond.b, bond.order),
                (id, new.id, 1),
                "{element}, {key}"
            );
            candidate.validate()?;
        }
    }
    Ok(())
}

#[test]
fn growth_rejects_silicon_and_boron_at_full_valence() -> Result<(), String> {
    for (element, valence) in [("Si", 4), ("B", 3)] {
        let mut doc = Document::default();
        let id = doc.add_atom(element, Point::default());
        for (x, y) in [(42., 0.), (0., 42.), (-42., 0.), (0., -42.)]
            .into_iter()
            .take(valence)
        {
            let neighbor = doc.add_atom("C", Point::new(x, y));
            doc.add_bond(id, neighbor, 1, "plain");
        }
        let error = atom_edit(&doc, id, "1", 42.)
            .ok_or("Missing growth")?
            .unwrap_err();
        assert!(
            error.starts_with("This atom has no available valence"),
            "{element}: {error}"
        );
    }
    Ok(())
}

#[test]
fn growth_rejects_a_boron_ring_radical() -> Result<(), String> {
    let mut doc = Document::default();
    let id = editing::ring(&mut doc, Point::default(), 6, false, 5.)[0];
    let atom = doc.atom_mut(id).ok_or("Missing ring atom")?;
    atom.element = "B".into();
    atom.radical_electrons = 1;
    let error = atom_edit(&doc, id, "1", 42.)
        .ok_or("Missing growth")?
        .unwrap_err();
    assert!(
        error.starts_with("This atom has no available valence"),
        "{error}"
    );
    Ok(())
}

#[test]
fn growth_rejects_silicon_with_explicit_hydrogens() -> Result<(), String> {
    let mut doc = Document::default();
    let id = editing::ring(&mut doc, Point::default(), 6, false, 5.)[0];
    let atom = doc.atom_mut(id).ok_or("Missing ring atom")?;
    atom.element = "Si".into();
    atom.explicit_h = 2;
    atom.no_implicit = true;
    let error = atom_edit(&doc, id, "1", 42.)
        .ok_or("Missing growth")?
        .unwrap_err();
    assert!(
        error.starts_with("This atom has no available valence"),
        "{error}"
    );
    Ok(())
}

#[test]
fn isotope_and_variables_preserve_their_distinct_semantics() -> Result<(), String> {
    let (doc, _, id) = ethane();
    let (isotope, _) = atom_edit(&doc, id, "d", 42.).ok_or("Missing deuterium")??;
    let atom = isotope.atom(id).ok_or("Missing isotope")?;
    assert_eq!((&*atom.element, atom.isotope), ("H", 2));
    for key in ["r", "x"] {
        let (variable, _) = atom_edit(&doc, id, key, 42.).ok_or("Missing variable")??;
        let atom = variable.atom(id).ok_or("Missing atom")?;
        assert_eq!(atom.element, "*");
        assert_eq!(atom.display.variable, Some(key.to_ascii_uppercase()));
    }
    Ok(())
}

#[test]
fn rings_share_terminal_atoms_and_fuse_bonds_without_duplicate_vertices() -> Result<(), String> {
    let (doc, _, end) = ethane();
    for (key, size) in [("3", 6), ("6", 6), ("7", 5), ("v", 3), ("u", 4)] {
        let (candidate, _) = ring_edit(&doc, Some(end), None, key, 42.).ok_or("Missing ring")??;
        assert_eq!(candidate.atoms.len(), size + 1, "{key}");
        assert_eq!(candidate.bonds.len(), size + 1, "{key}");
        candidate.validate()?;
    }
    let (a, b) = doc
        .bonds
        .first()
        .map(|b| (b.a, b.b))
        .ok_or("Missing bond")?;
    for (key, size) in [
        ("v", 3),
        ("4", 4),
        ("5", 5),
        ("6", 6),
        ("7", 7),
        ("8", 8),
        ("9", 6),
        ("0", 6),
        ("a", 6),
        ("z", 5),
    ] {
        let (candidate, _) =
            ring_edit(&doc, None, Some((a, b)), key, 42.).ok_or("Missing fused ring")??;
        assert_eq!(candidate.atoms.len(), size, "{key}");
        assert_eq!(candidate.bonds.len(), size, "{key}");
        candidate.validate()?;
    }
    Ok(())
}

#[test]
fn expanded_azide_and_magnesium_bromide_keep_visible_bonds() -> Result<(), String> {
    for key in ["M", "Z"] {
        for angle in (0..360).step_by(15) {
            let mut doc = Document::default();
            let c = doc.add_atom("C", Point::new(-42., 0.));
            let end = doc.add_atom("C", Point::default());
            doc.add_bond(c, end, 1, "plain");
            doc = crate::hotkeys::atom_edit(&doc, end, key, 42.)
                .ok_or("key")??
                .0;
            let members = doc.abbreviation(end).ok_or("group")?.members.clone();
            doc.expand_abbreviations(&members);
            let ids = doc.all_ids();
            crate::editing::transform_about(&mut doc, &ids, Point::default(), 1., angle as f32);
            let drawing = crate::scene::primitives(&doc);
            let strokes: usize = drawing
                .iter()
                .map(|p| match p {
                    crate::scene::Primitive::Line(_, _, _)
                    | crate::scene::Primitive::Polygon(_) => 1,
                    crate::scene::Primitive::Path { commands, .. } => commands
                        .iter()
                        .filter(|c| matches!(c, crate::graphics::PathCommand::Move(_)))
                        .count(),
                    _ => 0,
                })
                .sum();
            let expected = if key == "M" { 2 } else { 5 };
            assert_eq!(strokes, expected, "{key}, {angle} degrees");
        }
    }
    Ok(())
}

/// Turning a hydrogen bond into a real bond joins its two molecules. One with
/// a reaction role takes the other in; two with roles are refused by name.
#[test]
fn bonding_across_a_hydrogen_bond_keeps_reaction_roles_whole() -> Result<(), String> {
    use crate::reactions::{Role, assign};
    let mut doc = Document::default();
    let donor = doc.add_atom("O", Point::default());
    let h = doc.add_atom("H", Point::new(42., 0.));
    let acceptor = doc.add_atom("O", Point::new(84., 0.));
    let carbon = doc.add_atom("C", Point::new(126., 0.));
    doc.add_bond(donor, h, 1, "plain");
    doc.add_bond(acceptor, carbon, 1, "plain");
    doc.add_bond(h, acceptor, 0, "dotted");
    let arrow = doc.next_id();
    doc.arrows.push(crate::document::Arrow {
        start_anchor: None,
        end_anchor: None,
        id: arrow,
        start: Point::new(200., 0.),
        end: Point::new(300., 0.),
        kind: "forward".into(),
        control: None,
        cubic: None,
        nodes: Vec::new(),
        style: None,
        arc: None,
        purpose: Default::default(),
    });
    assign(&mut doc, arrow, &[donor], Role::Reactant)?;
    let joined = bond_edit(&doc, h, acceptor, BondPreset::Single)?;
    assert_eq!(
        joined.reactions[0].reactants[0].atoms,
        [donor, h, acceptor, carbon]
    );
    assign(&mut doc, arrow, &[acceptor], Role::Product)?;
    assert_eq!(
        bond_edit(&doc, h, acceptor, BondPreset::Single).unwrap_err(),
        "This joins separate reaction participants. Clear their reaction roles before joining them."
    );
    Ok(())
}
