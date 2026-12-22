use super::*;
use crate::{document::Point, engine::LocalEngine};

#[test]
fn descriptor_limits_allow_composition_but_invalid_rules_and_topology_do_not() {
    for (error, expected) in [
        ("Descriptor work limit exceeded", true),
        ("Descriptor hydrogen expansion exceeds 500,000 atoms", true),
        ("Invalid descriptor rule", false),
        ("Invalid descriptor ring data", false),
        ("Missing hydrogen parent", false),
    ] {
        assert_eq!(
            permits_drawn_properties(&Error::Chemistry(error.into())),
            expected
        );
    }
    assert!(!permits_drawn_properties(&Error::Identity));
    assert!(!permits_drawn_properties(&Error::Empty));
}

fn five_bonds() -> Document {
    let mut doc = Document::default();
    let carbon = doc.add_atom("C", Point::default());
    for (i, element) in ["N", "H", "F", "F", "F"].into_iter().enumerate() {
        let angle = std::f32::consts::TAU * i as f32 / 5.;
        let id = doc.add_atom(element, Point::new(28. * angle.cos(), 28. * angle.sin()));
        doc.add_bond(carbon, id, 1, "plain");
    }
    let nitrogen = &mut doc.atoms[1];
    nitrogen.charge = 1;
    nitrogen.explicit_h = 2;
    nitrogen.label_h = 3; // A cached label is not a third attached hydrogen.
    doc.atoms[2].isotope = 2;
    doc
}

#[tokio::test]
async fn hypervalent_properties_count_only_drawn_hydrogens_isotopes_and_charge() {
    let engine = LocalEngine::in_process();
    let doc = five_bonds();
    let error = engine
        .request(Request::molecule("analyze", doc.clone()))
        .await
        .unwrap_err();
    assert_eq!(
        error,
        "Properties: Atom 1: Explicit valence 5 is too large for C"
    );
    let (summary, drawn_only) = property_composition(&doc.clone().into()).unwrap();
    assert!(drawn_only);
    let PropertyAnalysis::Drawn(result) = engine.analyze_properties(doc).await.unwrap() else {
        panic!("the drawing cannot provide validated descriptors")
    };
    assert_eq!(result.reason, error);
    assert_eq!(result.formula, "CH3F3N+");
    assert_eq!(result.display_formula, "CH₂DF₃N⁺");
    let expected_mass = 12.011 + 2. * 1.008 + 2.014101778 + 3. * 18.998 + 14.007;
    let expected_exact =
        12. + 2. * 1.007825032 + 2.014101778 + 3. * 18.99840322 + 14.003074 - 0.00054857991;
    assert!((result.mass - expected_mass).abs() < 1e-9);
    assert!((result.exact_mass - expected_exact).abs() < 1e-9);
    assert_eq!(result.formula, summary.formula);
    assert_eq!(result.mass, summary.mass);
    assert_eq!(result.exact_mass, summary.exact_mass);
}

#[tokio::test]
async fn a_selected_illustration_keeps_the_same_drawn_properties() {
    let mut doc = five_bonds();
    for atom in &mut doc.atoms {
        atom.purpose = crate::purpose::Purpose::Illustration;
    }
    let (summary, drawn) = property_composition(&doc.clone().into()).unwrap();
    assert!(drawn);
    assert_eq!(summary.formula, "CH3F3N+");
    assert!(crate::ms_scissors::validate_mass_atoms(&doc).is_err());
    let PropertyAnalysis::Drawn(info) = LocalEngine::in_process()
        .analyze_properties(doc)
        .await
        .unwrap()
    else {
        panic!("an unsupported valence should show only the drawn atoms")
    };
    assert_eq!(summary.formula, info.formula);
}

#[tokio::test]
async fn cisplatin_and_salts_keep_strict_results_until_a_ligand_fails_validation() {
    let mut platinum = Document::default();
    let pt = platinum.add_atom("Pt", Point::default());
    for (element, x, y) in [
        ("N", 42., 0.),
        ("N", 0., 42.),
        ("Cl", -42., 0.),
        ("Cl", 0., -42.),
    ] {
        let ligand = platinum.add_atom(element, Point::new(x, y));
        if element == "N" {
            let atom = platinum.atom_mut(ligand).unwrap();
            atom.explicit_h = 3;
            atom.no_implicit = true;
            platinum.add_bond(ligand, pt, 5, "plain");
        } else {
            platinum.add_bond(pt, ligand, 1, "plain");
        }
    }
    let mut salt = Document::default();
    for (symbol, x, charge) in [("Na", 0., 1), ("Cl", 42., -1)] {
        let id = salt.add_atom(symbol, Point::new(x, 0.));
        salt.atom_mut(id).unwrap().charge = charge;
    }
    let mut organic = Document::default();
    organic.add_atom("C", Point::default());
    let engine = LocalEngine::in_process();
    for (doc, formula) in [(&platinum, "H6Cl2N2Pt"), (&salt, "ClNa"), (&organic, "CH4")] {
        let strict = engine
            .request(Request::molecule("analyze", doc.clone()))
            .await
            .unwrap()
            .analysis
            .unwrap();
        let PropertyAnalysis::Complete(result) =
            engine.analyze_properties(doc.clone()).await.unwrap()
        else {
            panic!("expected full results for {formula}")
        };
        assert_eq!(result.formula, formula);
        let (summary, drawn_only) = property_composition(&doc.clone().into()).unwrap();
        assert!(!drawn_only);
        assert_eq!(result.formula, summary.formula);
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            serde_json::to_value(strict).unwrap()
        );
    }
    platinum.atoms[1].explicit_h = 4;
    let PropertyAnalysis::Drawn(result) = engine.analyze_properties(platinum).await.unwrap() else {
        panic!("a neutral donor with four explicit H must fail valence validation")
    };
    assert_eq!(result.formula, "H7Cl2N2Pt");
    assert!(
        result.reason.contains("too large for N"),
        "{}",
        result.reason
    );
}

#[tokio::test]
async fn partial_properties_do_not_hide_invalid_or_unknown_drawings() {
    let engine = LocalEngine::in_process();
    for edit in [
        |doc: &mut Document| doc.atoms[1].element = "*".into(),
        |doc: &mut Document| doc.atoms[1].element = "Qq".into(),
        |doc: &mut Document| doc.atoms[2].isotope = 999,
        |doc: &mut Document| doc.bonds[0].b = u64::MAX,
        |doc: &mut Document| doc.bonds[0].order = 8,
        |doc: &mut Document| {
            doc.generic
                .alternatives
                .push(crate::generic::AlternativeSite {
                    atom: doc.atoms[0].id,
                    choices: ["C", "N"]
                        .map(|symbol| crate::generic::Alternative::Element {
                            symbol: symbol.into(),
                            isotope: 0,
                        })
                        .to_vec(),
                    excluded: false,
                })
        },
    ] {
        let mut doc = five_bonds();
        edit(&mut doc);
        assert!(
            property_composition(&doc.clone().into()).is_err(),
            "{doc:?}"
        );
        assert!(engine.analyze_properties(doc).await.is_err());
    }
}
