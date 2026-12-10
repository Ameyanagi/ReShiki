use super::*;
use crate::{
    qcdata::{MappedAtom, XtbMethod},
    reactions::ts_plan::{self, Side},
    xtb_data::arrow::test_fixtures::{claisen, diels_alder, hydrogen_transfer},
};

fn add_order_zero_bond(doc: &mut Document, plan: &TsPlan) {
    let [a, _, b, ..] = plan.start_atoms[..] else {
        panic!("expected at least three starting atoms");
    };
    doc.add_bond(a, b, 0, "dotted");
    assert_eq!(doc.bond_between(a, b).unwrap().1.order, 0);
}

fn pair(a: (&str, u32), b: (&str, u32)) -> [MappedAtom; 2] {
    [a, b].map(|(element, number)| MappedAtom {
        element: element.into(),
        number,
    })
}

// Expected values were captured from the original desktop launcher at e6cce7ee6.
#[test]
fn mapped_claisen_matches_the_desktop_request() {
    let (mut doc, arrow) = claisen();
    let plan = ts_plan::plan(&doc, arrow).unwrap();
    let atoms = doc.reactions[0].reactants[0].atoms.clone();
    let identity = crate::naming::selected_identity(&doc, &atoms)
        .unwrap()
        .smiles;
    crate::molecule_names::show(
        &mut doc,
        &atoms,
        "allyl vinyl ether".into(),
        identity,
        Default::default(),
        false,
    )
    .unwrap();
    let level = Level::gas(XtbMethod::Gfn2Xtb);
    let fallback = vec![Species {
        atoms: plan.start_atoms.clone(),
        coefficient: 1,
        product: false,
        charge: -1,
        multiplicity: 2,
    }];
    let frozen = prepare(
        &doc,
        arrow,
        plan.clone(),
        Options {
            level,
            images: 9,
            free_energy: true,
            endpoint_fallback: Some(fallback.clone()),
            automatic: true,
            charge: -1,
            unpaired: 1,
        },
        |_| None,
    )
    .unwrap();

    assert_eq!(frozen.arrow, 13);
    assert_eq!(frozen.search.level, level);
    assert_eq!(frozen.search.plan, plan);
    assert_eq!(frozen.search.plan.start, Side::Reactant);
    assert_eq!(frozen.search.plan.start_atoms, [1, 2, 3, 4, 5, 6]);
    assert_eq!(frozen.search.plan.dihydrogen, None);
    assert_eq!(frozen.search.images, 9);
    assert!(frozen.search.free_energy);
    assert_eq!((frozen.charge, frozen.unpaired), (-1, 1));
    assert_eq!(frozen.endpoint_fallback, Some(fallback));
    assert_eq!(
        frozen.mapping,
        TransitionStateMapping {
            formed: vec![pair(("C", 1), ("C", 6))],
            broken: vec![pair(("O", 3), ("C", 4))],
            hydrogen_moves: vec![],
            automatic: true,
        }
    );
    assert_eq!(
        frozen.context,
        TransitionStateContext {
            reactant_chemistry: "5fb89dba93d0fd1bb3fe5921b8156e71688f18c2d4d272ffb729e67f4d2bc79e"
                .into(),
            product_chemistry: "fa75eb1e7c30e3b553082424d1e8a66d29f46df701da7d3e4f989510341ab808"
                .into(),
            title: "allyl vinyl ether → C5H8O".into(),
            reactant: "allyl vinyl ether".into(),
            endpoint_complex: Some(false),
        }
    );
    assert_eq!(frozen.display_title, "allyl vinyl ether → C₅H₈O");
    let bonds = [(1, 2), (2, 3), (3, 4), (4, 5), (5, 6)];
    assert_eq!(drawn_bonds(&doc, &plan), bonds);
    add_order_zero_bond(&mut doc, &plan);
    assert_eq!(drawn_bonds(&doc, &plan), bonds);
}

#[test]
fn reverse_start_diels_alder_matches_the_desktop_request() {
    let (mut doc, arrow) = diels_alder();
    let plan = ts_plan::plan(&doc, arrow).unwrap();
    let diene = &doc.reactions[0].reactants[0].atoms;
    let level = Level::gas(XtbMethod::Gfn2Xtb);
    let frozen = prepare(
        &doc,
        arrow,
        plan.clone(),
        Options {
            level,
            images: 13,
            free_energy: false,
            endpoint_fallback: None,
            automatic: false,
            charge: 0,
            unpaired: 0,
        },
        |atoms| (atoms == diene).then(|| "buta-1,3-diene".into()),
    )
    .unwrap();

    assert_eq!(frozen.arrow, 13);
    assert_eq!(frozen.search.level, level);
    assert_eq!(frozen.search.plan, plan);
    assert_eq!(frozen.search.plan.start, Side::Product);
    assert_eq!(frozen.search.plan.start_atoms, [7, 8, 9, 10, 11, 12]);
    assert_eq!(frozen.search.plan.shape, (2, 1));
    assert_eq!(frozen.search.plan.dihydrogen, None);
    assert_eq!(frozen.search.images, 13);
    assert!(!frozen.search.free_energy);
    assert_eq!((frozen.charge, frozen.unpaired), (0, 0));
    assert_eq!(frozen.endpoint_fallback, None);
    assert_eq!(
        frozen.mapping,
        TransitionStateMapping {
            formed: vec![pair(("C", 1), ("C", 6)), pair(("C", 4), ("C", 5))],
            broken: vec![],
            hydrogen_moves: vec![],
            automatic: false,
        }
    );
    assert_eq!(
        frozen.context,
        TransitionStateContext {
            reactant_chemistry: "433c70f2ba536fddf13e3a44900ee15cd0dbde7353549658c8b1e4f776a920a5"
                .into(),
            product_chemistry: "1d2c6a0bf826abaf2204988b2f3c8a7423701861d15ea1af9376af892829ba2d"
                .into(),
            title: "buta-1,3-diene + C2H4 → C6H10".into(),
            reactant: "buta-1,3-diene".into(),
            endpoint_complex: Some(true),
        }
    );
    assert_eq!(frozen.display_title, "buta-1,3-diene + C₂H₄ → C₆H₁₀");
    let bonds = [(7, 8), (8, 9), (9, 10), (10, 11), (11, 12), (12, 7)];
    assert_eq!(drawn_bonds(&doc, &plan), bonds);
    add_order_zero_bond(&mut doc, &plan);
    assert_eq!(drawn_bonds(&doc, &plan), bonds);
}

// The hydrogen move matches `BondChanges::from_plan` on main at 9667cde00.
#[test]
fn hydrogen_transfer_keeps_its_move_and_solvent() {
    let (doc, arrow) = hydrogen_transfer();
    let plan = ts_plan::plan(&doc, arrow).unwrap();
    let level = Level {
        method: XtbMethod::Gfn2Xtb,
        solvent: Some("water"),
    };
    let frozen = prepare(
        &doc,
        arrow,
        plan,
        Options {
            level,
            images: 15,
            free_energy: false,
            endpoint_fallback: None,
            automatic: false,
            charge: 0,
            unpaired: 0,
        },
        |_| None,
    )
    .unwrap();

    assert_eq!(frozen.search.level, level);
    assert_eq!(frozen.search.plan.start, Side::Reactant);
    assert_eq!(
        frozen.mapping,
        TransitionStateMapping {
            formed: vec![],
            broken: vec![],
            hydrogen_moves: vec![pair(("C", 2), ("O", 3))],
            automatic: false,
        }
    );
}
