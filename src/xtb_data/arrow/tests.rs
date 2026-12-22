use super::{
    test_fixtures::{assign, claisen, diels_alder, molecule},
    *,
};
use crate::reactions::ts_plan;

fn pairs(bonds: &[[MappedAtom; 2]]) -> Vec<String> {
    bonds
        .iter()
        .map(|[a, b]| format!("{}{}–{}{}", a.element, a.number, b.element, b.number))
        .collect()
}

#[test]
fn the_run_captures_the_drawn_map_numbers() {
    let (mut doc, arrow) = claisen();
    let plan = ts_plan::plan(&doc, arrow).unwrap();
    let bonds = mapping(&doc, &plan);
    assert_eq!(pairs(&bonds.formed), ["C1–C6"]);
    assert_eq!(pairs(&bonds.broken), ["O3–C4"]);

    doc.atom_mut(plan.form[0].0).unwrap().map_num = 99;
    assert_eq!(
        pairs(&bonds.formed),
        ["C1–C6"],
        "edits must not change the run's map"
    );
}

#[test]
fn diels_alder_lists_bonds_in_arrow_direction_when_search_starts_on_product() {
    let (doc, arrow) = diels_alder();
    let plan = ts_plan::plan(&doc, arrow).unwrap();
    assert_eq!(plan.start, Side::Product);
    let bonds = mapping(&doc, &plan);
    assert_eq!(pairs(&bonds.formed), ["C1–C6", "C4–C5"]);
    assert!(bonds.broken.is_empty());
}

#[test]
fn a_scan_launched_on_both_products_stays_bound_to_its_arrow() {
    let mut doc = Document::default();
    let chloride = molecule(&mut doc, &[("Cl", 1)], &[]);
    let bromide = molecule(&mut doc, &[("C", 2), ("Br", 3)], &[(2, 3, 1)]);
    let chloride_product = molecule(&mut doc, &[("C", 2), ("Cl", 1)], &[(2, 1, 1)]);
    let leaving = molecule(&mut doc, &[("Br", 3)], &[]);
    let arrow = assign(
        &mut doc,
        &[&chloride, &bromide],
        &[&chloride_product, &leaving],
    );
    let atoms = |molecules: &[&std::collections::BTreeMap<u32, u64>]| {
        molecules
            .iter()
            .flat_map(|molecule| molecule.values().copied().map(Some))
            .collect::<Vec<_>>()
    };

    for side in [
        atoms(&[&chloride, &bromide]),
        atoms(&[&chloride_product, &leaving]),
    ] {
        assert_eq!(bound_arrow(&doc, arrow, &side), Some(arrow));
    }
    assert_eq!(
        bound_arrow(&doc, arrow, &atoms(&[&chloride, &leaving])),
        None
    );
}

#[test]
fn a_bracketed_transition_state_binds_only_the_outer_endpoints() {
    let mut doc = Document::from_native_file(include_bytes!(
        "../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    ))
    .unwrap();
    let outer = doc.reactions.remove(0);
    let previews = reactions::Previews::new(&doc);
    let first = previews.raw(19).unwrap();
    let second = previews.raw(20).unwrap();
    let middle = first.products[0].atoms[0];
    let product = second.products[0].atoms[0];
    doc.reactions = vec![first, second];

    for id in [19, 20] {
        let step = search_reaction(&doc, id).unwrap();
        assert_eq!(step.arrow, 19);
        assert_eq!(step.products, outer.products);
        assert_eq!(bound_arrow(&doc, id, &[Some(product)]), Some(19));
        assert_eq!(bound_arrow(&doc, id, &[Some(middle)]), None);
    }
    assert_eq!(doc.reactions.len(), 2);
}

#[test]
fn accepted_search_stays_current_on_either_transition_state_arrow_after_reopening() {
    let mut doc = Document::from_native_file(include_bytes!(
        "../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    ))
    .unwrap();
    doc.reactions.clear();
    for assigned in [false, true] {
        if assigned {
            let previews = reactions::Previews::new(&doc);
            doc.reactions = vec![previews.raw(19).unwrap(), previews.raw(20).unwrap()];
        }
        let (accepted, run) = review::accept(review::review(&doc, 20, Default::default())).unwrap();
        let plan = run.search.unwrap().plan;
        let reaction = search_reaction(&accepted, 19).unwrap();
        let mut search: TransitionStateRun = serde_json::from_value(serde_json::json!({
            "saddle_converged": true,
            "imaginary": 1,
            "climbing_image": 1,
            "mapping": mapping(&accepted, &plan),
            "context": context(&accepted, &reaction, &plan, String::new(), None),
            "diagnostics": [],
        }))
        .unwrap();

        let mut reopened = Document::from_native_file(&accepted.file_json().unwrap()).unwrap();
        assert_eq!(reopened.reactions, doc.reactions);
        for arrow in [19, 20] {
            search.arrow = Some(arrow);
            assert_eq!(current_plan(&reopened, arrow).unwrap(), plan);
            assert!(!saved_search_stale(&reopened, &search));
        }
        reopened.atom_mut(13).unwrap().map_num = 99;
        assert!(saved_search_stale(&reopened, &search));
    }
}

#[test]
fn reaction_label_uses_names_then_formulas() {
    let (mut doc, arrow) = claisen();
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
    let reaction = reactions::preview(&doc, arrow).unwrap();
    let label = reaction_label(&doc, Some(&reaction), |_| None);
    assert_eq!(label.title(), "allyl vinyl ether → C₅H₈O");
    assert_eq!(label.first_reactant(), Some("allyl vinyl ether"));
    assert_eq!(label.formula(), "C₅H₈O → C₅H₈O");
}

#[test]
fn reaction_label_prefers_drawn_compound_labels_and_custom_names() {
    let (mut doc, arrow) = claisen();
    let atoms = doc.reactions[0].reactants[0].atoms.clone();
    let cached = |ids: &[u64]| (ids == atoms).then(|| "allyl vinyl ether".into());
    let label = |doc: &Document| {
        let reaction = reactions::preview(doc, arrow).unwrap();
        reaction_label(doc, Some(&reaction), cached)
    };
    assert_eq!(label(&doc).title(), "allyl vinyl ether → C₅H₈O");
    crate::linked_properties::rename(
        &mut doc,
        &atoms,
        "Starting ether",
        Default::default(),
        false,
    )
    .unwrap();
    assert_eq!(label(&doc).title(), "Starting ether → C₅H₈O");
    crate::compound_numbers::number(&mut doc, &atoms, Default::default()).unwrap();
    let annotation = crate::compound_numbers::label(&doc, &atoms)
        .unwrap()
        .annotation;
    doc.annotations
        .iter_mut()
        .find(|label| label.id == annotation)
        .unwrap()
        .text = "1a".into();
    doc.reactions[0].reactants[0].coefficient = 2;
    let label = label(&doc);
    assert_eq!(label.title(), "2 1a → C₅H₈O");
    assert_eq!(
        label.formula(),
        "2 C₅H₈O → C₅H₈O",
        "the name line's tooltip keeps formulas and coefficients"
    );
}

#[test]
fn species_title_formula_uses_plain_digits_and_the_requested_atoms() {
    let (doc, _) = claisen();
    assert_eq!(
        species_formula(&doc, &doc.reactions[0].reactants[0].atoms).as_deref(),
        Some("C5H8O")
    );
}

#[test]
fn wave_one_reaction_title_subscripts_formula_counts() {
    let (doc, arrow) = claisen();
    let reaction = reactions::preview(&doc, arrow).unwrap();
    assert_eq!(
        reaction_label(&doc, Some(&reaction), |_| None).title(),
        "C₅H₈O → C₅H₈O"
    );
}

#[test]
fn wave_one_legacy_esterification_uses_drawn_species_captions() {
    let doc = Document::from_json(include_bytes!(
        "../../../tests/fixtures/esterification-scheme.rsk"
    ))
    .unwrap();
    let arrow = doc.reactions.first().unwrap().arrow;
    let reaction = reactions::preview(&doc, arrow).unwrap();
    let label = reaction_label(&doc, Some(&reaction), |_| Some("cached".into()));
    assert_eq!(
        label.title(),
        "Acetic acid + Ethanol → Ethyl acetate + Water"
    );
}
