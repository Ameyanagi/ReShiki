use super::*;
use crate::{document::Point, editing};

#[test]
fn ethanol_cuts_keep_original_hydrogens_and_conserve_mass() -> Result<(), String> {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    doc.add_atom("*", Point::new(-50., 0.)); // Unrelated, unresolved molecule.
    let b = doc.add_atom("C", Point::new(42., 0.));
    let o = doc.add_atom("O", Point::new(84., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.add_bond(b, o, 1, "plain");
    doc.atoms[0].label_h = 1; // Stale display label.
    doc.atoms[2].explicit_h = 2;
    doc.atoms[2].no_implicit = true;
    let before = doc.clone();
    let molecule = prepare(&doc, o)?;
    assert_eq!(molecule.ids(), [a, b, o]);
    assert_eq!(molecule.notice(), None); // A stale label alone is not normalization.
    let parent = molecule.fragments(&[])?;
    assert_eq!(parent.len(), 1);
    assert_eq!(parent[0].formula, "C₂H₆O");
    assert_eq!(parent[0].radicals, 0);
    assert!((parent[0].exact_mass - 46.041864812).abs() < 1e-10);

    let two = molecule.fragments(&[(o, b), (b, o)])?;
    assert_eq!(two.len(), 2);
    assert_eq!(two[0].ids, [a, b]);
    assert_eq!(two[0].formula, "C₂H₅");
    assert_eq!(two[1].formula, "HO");
    assert!(two.iter().all(|f| f.radicals == 1));
    let three = molecule.fragments(&[(b, a), (o, b)])?;
    assert_eq!(three.len(), 3);
    assert_eq!(three[0].formula, "CH₃");
    assert_eq!(three[1].formula, "CH₂");
    assert_eq!(three[1].radicals, 2);
    assert_eq!(three[2].formula, "HO");
    for parts in [two, three] {
        assert!(
            (parts.iter().map(|f| f.exact_mass).sum::<f64>() - parent[0].exact_mass).abs() < 1e-10
        );
    }
    assert_eq!(doc, before);
    Ok(())
}

#[test]
fn multiple_bonds_give_one_electron_per_pair_to_each_end() -> Result<(), String> {
    for (order, formula) in [(2, "CH₂"), (3, "CH")] {
        let mut doc = Document::default();
        let a = doc.add_atom("C", Point::default());
        let b = doc.add_atom("C", Point::new(42., 0.));
        doc.add_bond(a, b, order, "plain");
        let parts = prepare(&doc, a)?.fragments(&[(a, b)])?;
        assert_eq!(parts.len(), 2);
        assert!(
            parts
                .iter()
                .all(|f| f.formula == formula && f.radicals == u32::from(order))
        );
    }
    Ok(())
}

#[test]
fn opening_and_splitting_a_ring_counts_both_cut_ends() -> Result<(), String> {
    let mut doc = Document::default();
    let ids = editing::ring(&mut doc, Point::default(), 6, false, 42.);
    let molecule = prepare(&doc, ids[0])?;
    let first = (ids[0], ids[1]);
    let opposite = (ids[3], ids[4]);
    let opened = molecule.fragments(&[first])?;
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].ids, ids);
    assert_eq!(opened[0].formula, "C₆H₁₂");
    assert_eq!(opened[0].radicals, 2);
    let parts = molecule.fragments(&[first, opposite])?;
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|f| f.formula == "C₃H₆" && f.radicals == 2));

    for bond in &mut doc.bonds {
        bond.order = 4;
    }
    let benzene = prepare(&doc, ids[0])?;
    let parts = benzene.fragments(&[first, opposite])?;
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|f| f.formula == "C₃H₃" && f.radicals == 3));
    for (i, bond) in doc.bonds.iter_mut().enumerate() {
        bond.order = if i % 2 == 0 { 2 } else { 1 };
    }
    let alternating = prepare(&doc, ids[0])?;
    assert_eq!(alternating.notice(), None);
    for bond in &doc.bonds {
        let opened = alternating.fragments(&[(bond.a, bond.b)])?;
        assert_eq!(opened[0].radicals, 2 * u32::from(bond.order));
    }
    Ok(())
}

#[test]
fn labelled_methylammonium_keeps_explicit_deuterium_and_ion_mass() -> Result<(), String> {
    let mut doc = Document::default();
    let c = doc.add_atom("C", Point::default());
    let n = doc.add_atom("N", Point::new(42., 0.));
    let d = doc.add_atom("H", Point::new(-42., 0.));
    doc.add_bond(c, n, 1, "plain");
    doc.add_bond(c, d, 1, "plain");
    doc.atoms[0].isotope = 13;
    doc.atoms[1].charge = 1;
    doc.atoms[2].isotope = 2;
    let parts = prepare(&doc, n)?.fragments(&[(n, c)])?;
    assert_eq!(parts[0].formula, "¹³CH₂²H");
    assert_eq!(parts[0].atoms[0].hydrogens, 2);
    assert_eq!(parts[0].atoms[1].isotope, 2);
    assert_eq!(parts[0].charge, 0);
    assert!((parts[0].exact_mass - (13.00335484 + 2. * 1.007825032 + 2.014101778)).abs() < 1e-10);
    assert_eq!(parts[1].formula, "H₃N⁺");
    assert_eq!(parts[1].charge, 1);
    assert_eq!(parts[1].radicals, 1);
    assert!((parts[1].exact_mass - (14.003074 + 3. * 1.007825032 - 0.00054857991)).abs() < 1e-10);
    Ok(())
}

#[test]
fn existing_radical_electrons_are_additive() -> Result<(), String> {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("C", Point::new(42., 0.));
    doc.add_bond(a, b, 1, "plain");
    doc.atoms[0].radical_electrons = 1;
    doc.atoms[0].explicit_h = 2;
    doc.atoms[0].no_implicit = true;
    let parts = prepare(&doc, b)?.fragments(&[(a, b)])?;
    assert_eq!(parts[0].formula, "CH₂");
    assert_eq!(parts[0].radicals, 2);
    assert_eq!(parts[0].atoms[0].radical_electrons, 2);
    assert_eq!(parts[1].radicals, 1);
    Ok(())
}

#[test]
fn unresolved_masses_and_missing_bonds_fail_without_guessing() -> Result<(), String> {
    let mut doc = Document::default();
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("*", Point::new(42., 0.));
    assert!(prepare(&doc, 999).is_err());
    doc.atoms[0].purpose = crate::purpose::Purpose::Illustration;
    assert!(prepare(&doc, a).is_err());
    doc.atoms[0].purpose = crate::purpose::Purpose::Reference;
    assert!(prepare(&doc, a)?.fragments(&[(a, b)]).is_err());
    doc.atoms[0].purpose = crate::purpose::Purpose::Chemistry;
    doc.add_bond(a, b, 1, "plain");
    assert!(prepare(&doc, a).is_err());
    doc.atoms[1].element = "C".into();
    doc.atoms[1].isotope = 299;
    assert!(prepare(&doc, a).is_err());
    doc.atoms[1].isotope = 0;
    doc.bonds[0].order = 7;
    assert!(prepare(&doc, a).is_err());
    Ok(())
}

#[test]
fn ring_with_a_metal_contact_is_not_a_free_ligand() -> Result<(), String> {
    let mut doc = Document::default();
    let ids = editing::ring(&mut doc, Point::default(), 6, true, 42.);
    let center = crate::projection::add_centroid(&mut doc, &ids)?;
    prepare(&doc, ids[0])?;
    let metal = doc.add_atom("Fe", Point::new(0., 60.));
    doc.add_bond(center, metal, crate::bonds::DATIVE, "plain");
    for id in [ids[0], metal] {
        assert!(prepare(&doc, id).unwrap_err().contains("ring-centre"));
    }
    let other = doc.add_atom("C", Point::new(300., 0.));
    prepare(&doc, other)?;
    Ok(())
}

#[test]
fn normalized_nitro_cuts_use_the_assigned_charges_and_bond_orders() -> Result<(), String> {
    let mut doc = Document::default();
    let c = doc.add_atom("C", Point::default());
    let n = doc.add_atom("N", Point::new(42., 0.));
    let a = doc.add_atom("O", Point::new(63., -36.));
    let b = doc.add_atom("O", Point::new(63., 36.));
    doc.add_bond(c, n, 1, "plain");
    doc.add_bond(n, a, 2, "plain");
    doc.add_bond(n, b, 2, "plain");
    doc.atoms[0].label_h = 1;
    let before = doc.clone();
    let molecule = prepare(&doc, c)?;
    assert_eq!(
        molecule.notice(),
        Some("Using normalized bond orders and charges")
    );
    let parts = molecule.fragments(&[(n, a), (n, b)])?;
    assert_eq!(parts[0].ids, [c, n]);
    assert_eq!(parts[0].atoms[0].hydrogens, 3);
    assert_eq!(parts[0].atoms[1].charge, 1);
    assert_eq!(parts[0].charge, 1);
    assert_eq!(parts[0].radicals, 3);
    assert_eq!(parts[1].ids, [a]);
    assert_eq!(parts[1].formula, "O⁻");
    assert_eq!(parts[1].charge, -1);
    assert_eq!(parts[1].radicals, 1);
    assert!((parts[1].exact_mass - (15.99491462 + 0.00054857991)).abs() < 1e-10);
    assert_eq!(parts[2].ids, [b]);
    assert_eq!(parts[2].charge, 0);
    assert_eq!(parts[2].radicals, 2);
    assert!((parts[2].exact_mass - 15.99491462).abs() < 1e-10);
    assert_eq!(doc, before);

    let ring = editing::ring(&mut doc, Point::new(300., 0.), 6, true, 5.);
    doc.add_bond(c, ring[0], 1, "plain");
    assert_eq!(
        prepare(&doc, c)?.notice(),
        Some("Using normalized bond orders and charges. Aromatic circles use one Kekulé form")
    );
    Ok(())
}

#[test]
fn mixed_biphenyl_keeps_explicit_bonds_and_assigns_only_the_circle() -> Result<(), String> {
    for phase in [0, 1] {
        let mut doc = Document::default();
        let left = editing::ring(&mut doc, Point::default(), 6, false, 5.);
        for (i, bond) in doc.bonds.iter_mut().enumerate() {
            bond.order = if i % 2 == phase { 2 } else { 1 };
        }
        let right = editing::ring(&mut doc, Point::new(300., 0.), 6, true, 5.);
        doc.add_bond(left[0], right[0], 1, "plain");
        assert_eq!(crate::aromatic::circles(&doc).len(), 1);
        let before = doc.clone();
        let molecule = prepare(&doc, right[0])?;
        assert_eq!(
            molecule.notice(),
            Some("Aromatic circles use one Kekulé form")
        );
        let whole = molecule.fragments(&[])?;
        assert_eq!(whole[0].ids, molecule.ids());
        assert_eq!(whole[0].formula, "C₁₂H₁₀");
        assert_eq!(whole[0].charge, 0);
        assert!((whole[0].exact_mass - (144. + 10. * 1.007825032)).abs() < 1e-10);
        let mut circle_doubles = 0;
        for drawn in &doc.bonds {
            let parts = molecule.fragments(&[(drawn.a, drawn.b)])?;
            let radicals = parts.iter().map(|part| part.radicals).sum::<u32>();
            if drawn.order == 4 {
                assert!(matches!(radicals, 2 | 4));
                circle_doubles += usize::from(radicals == 4);
            } else {
                assert_eq!(radicals, 2 * u32::from(drawn.order));
            }
        }
        assert_eq!(circle_doubles, 3);
        assert_eq!(doc, before);
    }
    Ok(())
}
