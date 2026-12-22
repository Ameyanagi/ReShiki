use super::*;
use crate::{
    arrow_labels::ArrowLabel,
    arrows::{ArrowStyle, Preset},
    document::{Annotation, Arrow, Point},
    purpose::Purpose,
    reactions::{Participant as Term, Reaction},
};
use serde_json::json;

const CHAIN: &[u8] =
    include_bytes!("../../../../tests/fixtures/chemdraw-arrows/reaction-source.rsk");
const ESTER: &[u8] = include_bytes!("../../../../tests/fixtures/esterification-scheme.rsk");

fn arrow(doc: &mut Document, preset: Preset) -> u64 {
    let id = doc.next_id();
    doc.arrows.push(Arrow::new(
        id,
        Point::new(-50., 0.),
        Point::new(50., 0.),
        preset,
        ArrowStyle::preset(preset),
    ));
    id
}

fn term(ids: &[u64]) -> Term {
    Term {
        atoms: ids.to_vec(),
        coefficient: 1,
    }
}

#[test]
fn native_links_follow_the_same_drawn_intermediate_through_a_branch_and_merge() {
    // Arrows 7 and 11 connect CCO → CCN → CCN. The two CCN drawings
    // are distinct. Branch from the first and merge with the second.
    let mut doc = Document::from_native_file(CHAIN).unwrap();
    let water = doc.add_atom("O", Point::new(0., 200.));
    let ammonia = doc.add_atom("N", Point::new(0., 400.));
    let branch = arrow(&mut doc, Preset::Forward);
    let merge = arrow(&mut doc, Preset::Forward);
    let mut other = Reaction::new(branch);
    other.reactants.push(term(&[6, 4, 5]));
    other.products.push(term(&[water]));
    doc.reactions.push(other);
    let mut joint = Reaction::new(merge);
    joint.reactants = vec![term(&[water]), term(&[8, 9, 10])];
    joint.products.push(term(&[ammonia]));
    doc.reactions.push(joint);
    let before = doc.file_json().unwrap();
    let book = read_rsk(&before).unwrap();
    assert_eq!(book.summary.ready, 4);
    assert!(!book.summary.incomplete);
    assert_eq!(book.steps[0].reactants[0].smiles.as_deref(), Some("CCO"));
    assert_eq!(book.steps[0].products[0].smiles.as_deref(), Some("CCN"));
    assert_eq!(book.steps[1].products[0].smiles.as_deref(), Some("CCN"));
    assert_eq!(book.steps[0].drawing_ids(), [1, 2, 3, 4, 5, 6, 7]);
    let edges: Vec<_> = book
        .links
        .iter()
        .map(|link| {
            (
                link.from_step,
                link.product_index,
                link.to_step,
                link.reactant_index,
            )
        })
        .collect();
    assert_eq!(
        edges,
        [
            (7, 0, 11, 0),
            (7, 0, branch, 0),
            (11, 0, merge, 1),
            (branch, 0, merge, 0)
        ]
    );
    assert_eq!(book, extract(&doc));
    assert_eq!(doc.file_json().unwrap(), before);
    doc.reactions.reverse();
    doc.arrows.reverse();
    for atom in &mut doc.atoms {
        atom.position.y += 100.;
    }
    assert_eq!(
        serde_json::to_vec(&book).unwrap(),
        serde_json::to_vec(&extract(&doc)).unwrap()
    );
}

#[test]
fn native_identical_species_on_independent_routes_do_not_imply_a_link() {
    let mut doc = Document::from_native_file(CHAIN).unwrap();
    // Keep the first step. Reverse the roles of the second so its reactant
    // is another CCN drawing, then give it a product of its own.
    let product = doc.add_atom("O", Point::new(123., 123.));
    doc.reactions[1].reactants = vec![term(&[8, 9, 10])];
    doc.reactions[1].products = vec![term(&[product])];
    let book = extract(&doc);
    assert_eq!(
        book.steps[0].products[0].smiles,
        book.steps[1].reactants[0].smiles
    );
    assert!(book.links.is_empty());
    // Even when both starting material and product lie beside the second
    // arrow, removing its recorded roles leaves it unassigned.
    doc.reactions.pop();
    let book = extract(&doc);
    assert_eq!(book.steps.len(), 1);
    assert_eq!(book.summary.unassigned_arrows[0].object_id, Some(11));
    assert!(book.summary.incomplete);
}

#[test]
fn native_uses_only_arrow_links_and_retains_the_verbatim_condition_and_source() {
    let mut doc = Document::from_native_file(ESTER).unwrap();
    // The legacy role list includes all four captions, two plus signs and
    // the text over the arrow. None of those IDs is an arrow label yet.
    assert!(extract(&doc).steps[0].conditions.is_empty());
    let id = doc.next_id();
    doc.annotations.push(Annotation {
        id,
        text: "  under N₂\n overnight  ".into(),
        position: Point::new(444., 88.),
        angle: 0.,
        format: Default::default(),
        background: None,
    });
    for (annotation, side) in [(18, Side::Above), (id, Side::Below)] {
        doc.arrow_labels.push(ArrowLabel {
            arrow: 22,
            annotation,
            side,
            gap: None,
        });
    }
    let catalyst = doc.add_atom("O", Point::new(200., -75.));
    doc.reactions[0].agents.push(term(&[catalyst]));
    doc.reactions[0].reactants[1].coefficient = 2;
    let book = read_rsk(&doc.file_json().unwrap()).unwrap();
    assert_eq!(book, extract(&doc));
    let step = &book.steps[0];
    assert_eq!(step.status, Status::Ready);
    assert_eq!(step.conditions.len(), 2);
    assert_eq!(step.conditions[0].side, Side::Above);
    assert_eq!(step.conditions[0].text.as_deref(), Some("H₂SO₄, heat"));
    assert_eq!(step.conditions[1].side, Side::Below);
    assert_eq!(
        step.conditions[1].text.as_deref(),
        Some("  under N₂\n overnight  ")
    );
    assert_eq!(step.agents[0].smiles.as_deref(), Some("O"));
    assert_eq!(step.reactants[1].coefficient, Coefficient::Recorded(2));
    assert_eq!(step.reactants[1].smiles.as_deref(), Some("CCO"));
    assert_eq!(step.arrows[0].object_id, Some(22));
    assert!(step.drawing_ids().contains(&id));
    assert!(!step.drawing_ids().contains(&15));
    let output = serde_json::to_value(&book).unwrap();
    assert_eq!(output["version"], 1);
    assert_eq!(output["format"], "rsk");
    assert_eq!(
        output["steps"][0]["conditions"][0],
        json!({
            "source": {"page_id":null, "object_id":18, "drawing_ids":[18], "resolution":"resolved"},
            "side":"above", "text":"H₂SO₄, heat", "smiles":null
        })
    );
}

#[test]
fn native_coefficient_provenance_distinguishes_an_omission_from_an_explicit_one() {
    let mut file: serde_json::Value = serde_json::from_slice(CHAIN).unwrap();
    file["reactions"][0]["reactants"][0]
        .as_object_mut()
        .unwrap()
        .remove("coefficient");
    let book = read_rsk(&serde_json::to_vec(&file).unwrap()).unwrap();
    assert_eq!(
        book.steps[0].reactants[0].coefficient,
        Coefficient::Defaulted(1)
    );
    assert_eq!(
        book.steps[0].products[0].coefficient,
        Coefficient::Recorded(1)
    );
    assert_eq!(
        book.steps[1].reactants[0].coefficient,
        Coefficient::Recorded(1)
    );
    assert_eq!(
        serde_json::to_value(book.steps[0].reactants[0].coefficient).unwrap(),
        json!({"status":"defaulted","value":1})
    );
    file["reactions"][0]["arrow"] = json!(999);
    assert!(read_rsk(&serde_json::to_vec(&file).unwrap()).is_err());
}

#[test]
fn native_salt_stereo_and_collapsed_boc_survive_as_one_participant() {
    let mut doc = Document::from_native_file(include_bytes!(
        "../../../../tests/fixtures/assistant-benchmark/v1/boc-l-ala-sodium.rsk"
    ))
    .unwrap();
    let mut step = Reaction::new(arrow(&mut doc, Preset::Forward));
    step.reactants.push(term(&(1..=14).collect::<Vec<_>>()));
    step.products
        .push(term(&[doc.add_atom("O", Point::new(300., 20.))]));
    doc.reactions.push(step);
    let book = read_rsk(&doc.file_json().unwrap()).unwrap();
    let step = &book.steps[0];
    assert_eq!(step.status, Status::Ready);
    assert_eq!(step.reactants.len(), 1);
    assert_eq!(step.reactants[0].source.drawing_ids.len(), 14);
    assert_eq!(
        step.reactants[0].smiles.as_deref(),
        Some("C[C@H](NC(=O)OC(C)(C)C)C(=O)[O-].[Na+]")
    );
}

#[test]
fn native_retains_unsupported_and_missing_fields_beside_a_healthy_step() {
    let mut doc = Document::from_native_file(CHAIN).unwrap();
    let mut bad = Reaction::new(arrow(&mut doc, Preset::Forward));
    let left = doc.add_atom("C", Point::new(400., 140.));
    let right = doc.add_atom("C", Point::new(445., 140.));
    doc.add_bond(left, right, 7, "plain");
    bad.reactants.push(term(&[left, right]));
    doc.reactions.push(bad);
    let unassigned = arrow(&mut doc, Preset::Forward);
    arrow(&mut doc, Preset::Fishhook);
    arrow(&mut doc, Preset::Resonance);
    let illustration = arrow(&mut doc, Preset::Forward);
    crate::purpose::set(&mut doc, &[illustration], Purpose::Illustration);
    let book = read_rsk(&doc.file_json().unwrap()).unwrap();
    assert!(book.summary.incomplete);
    assert_eq!((book.summary.ready, book.summary.partial), (2, 1));
    assert_eq!(book.summary.unassigned_arrows.len(), 1);
    assert_eq!(
        book.summary.unassigned_arrows[0].object_id,
        Some(unassigned)
    );
    let step = &book.steps[2];
    assert_eq!(step.status, Status::Partial);
    assert_eq!(step.reactants[0].source.drawing_ids, [left, right]);
    assert_eq!(step.reactants[0].source.resolution, Resolution::Resolved);
    assert!(step.reactants[0].smiles.is_none());
    assert_eq!(step.diagnostics[0].field, "reactants[0].smiles");
    assert!(step.diagnostics[0].message.contains("partial bonds"));
    assert_eq!(step.diagnostics[1].field, "products");
}
