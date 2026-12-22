use super::*;
use crate::{
    attachments::Kind,
    document::{Arrow, Atom, Bond},
    ops::{
        headless::HeadlessHost,
        host::{Call, ToolHost},
        store::Req,
        wire::RequestId,
    },
    pictures::Picture,
    scientific::SymbolKind,
};
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicI64, Ordering},
};

/// A 2 × 1 RGBA PNG.
const PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAABCAYAAAD0In+KAAAADklEQVR4nGP4z8AAQv8BD/kD/YURmXYAAAAASUVORK5CYII=";

/// The JSON keys a summary may hold numbers under, besides `counts`.
const NUMERIC_KEYS: [&str; 12] = [
    "x",
    "y",
    "charge",
    "isotope",
    "map_num",
    "explicit_h",
    "radical_electrons",
    "unpaired_electrons",
    "order",
    "coefficient",
    "width_pixels",
    "height_pixels",
];

fn host_with(budgets: Budgets) -> HeadlessHost {
    HeadlessHost::new("9.8.7", budgets)
}

fn call(tool: &str, arguments: Value) -> Call {
    static NEXT: AtomicI64 = AtomicI64::new(1);
    Call {
        principal: Principal::local(),
        request: RequestId::Int(NEXT.fetch_add(1, Ordering::Relaxed)),
        tool: tool.into(),
        arguments,
        progress: None,
    }
}

/// The IDs of [`everything`]'s objects.
struct Ids {
    ring: [u64; 3],
    point: u64,
    metal: u64,
    oxide: u64,
    variable: u64,
    methyl: u64,
    caption: u64,
    arrow: u64,
    picture: u64,
    symbol: u64,
    group: u64,
}

/// Every object kind: a three-carbon ring under a multi-center attachment
/// point bonded to iron, a charged isotopic oxygen radical, a variable atom,
/// an abbreviation, a caption, an arrow, a picture, a symbol, a reaction and
/// a group.
fn everything() -> (Document, Ids) {
    let mut doc = Document::default();
    let ring = [
        doc.add_atom("C", Point::new(0., 0.)),
        doc.add_atom("C", Point::new(30., 0.)),
        doc.add_atom("C", Point::new(15., 26.)),
    ];
    doc.add_bond(ring[0], ring[1], 1, "plain");
    doc.add_bond(ring[1], ring[2], 2, "plain");
    doc.add_bond(ring[2], ring[0], 1, "wedge");
    let point = attachments::add(&mut doc, &ring, Kind::MultiCenter).unwrap();
    let metal = doc.add_atom("Fe", Point::new(15., 60.));
    doc.add_bond(point, metal, 1, "plain");
    let oxide = doc.add_atom("O", Point::new(200., 0.));
    let atom = doc.atom_mut(oxide).unwrap();
    atom.charge = -1;
    atom.isotope = 18;
    atom.explicit_h = 1;
    atom.radical_electrons = 1;
    let variable = doc.add_atom("*", Point::new(240., 0.));
    doc.atom_mut(variable).unwrap().display.variable = Some("R".into());
    let methyl = doc.add_atom("C", Point::new(270., 0.));
    doc.abbreviations.push(
        serde_json::from_value(json!({"label": "Me", "anchor": methyl, "members": [methyl]}))
            .unwrap(),
    );
    let caption = doc.next_id();
    doc.annotations.push(crate::document::Annotation {
        background: None,
        angle: 0.,
        id: caption,
        position: Point::new(100., -20.),
        text: "heat".into(),
        format: Default::default(),
    });
    let arrow = doc.next_id();
    doc.arrows.push(Arrow {
        arc: None,
        start_anchor: None,
        end_anchor: None,
        id: arrow,
        start: Point::new(80., 0.),
        end: Point::new(160., 0.),
        kind: "forward".into(),
        control: None,
        cubic: None,
        nodes: Vec::new(),
        style: None,
        purpose: Default::default(),
    });
    let png: Picture = serde_json::from_value(json!(PNG_BASE64)).unwrap();
    let picture = doc.next_id();
    doc.graphics
        .push(png.graphic(picture, Point::new(0., 100.)));
    let symbol = doc.next_id();
    let mut plus = png.graphic(symbol, Point::new(40., 100.));
    plus.picture = None;
    plus.kind = GraphicKind::Symbol(SymbolKind::Plus);
    doc.graphics.push(plus);
    doc.reactions.push(
        serde_json::from_value(json!({
            "arrow": arrow,
            "reactants": [{"atoms": [ring[0], ring[1], ring[2], point, metal], "coefficient": 2}],
            "products": [{"atoms": [oxide]}],
            "annotations": [caption],
        }))
        .unwrap(),
    );
    let group = doc.next_id();
    doc.groups.push(
        serde_json::from_value(
            json!({"id": group, "members": [oxide, variable], "integral": true}),
        )
        .unwrap(),
    );
    let ids = Ids {
        ring,
        point,
        metal,
        oxide,
        variable,
        methyl,
        caption,
        arrow,
        picture,
        symbol,
        group,
    };
    (doc, ids)
}

/// A host holding `doc` as a session document, and its handle.
fn hosting(doc: Document, budgets: Budgets) -> (HeadlessHost, String) {
    let host = host_with(budgets);
    let created = host
        .store()
        .create(&Req::detached(Principal::local(), Access::Edit), doc)
        .unwrap();
    (host, created.handle.as_str().to_owned())
}

async fn inspect_call(host: &HeadlessHost, handle: &str, ids: Value) -> ToolResult {
    host.call(call("inspect", json!({"document": handle, "ids": ids})))
        .await
        .unwrap()
}

async fn inspect_ok(host: &HeadlessHost, handle: &str, ids: Value) -> Value {
    let result = inspect_call(host, handle, ids).await;
    assert!(!result.is_error, "{:?}", result.value);
    assert!(result.images.is_empty() && result.files.is_empty());
    assert_eq!(result.value["warnings"], json!([]));
    assert_eq!(result.value["validation"], json!({"status": "valid"}));
    assert_eq!(
        result.value["versions"],
        crate::ops::wire::versions_json(&Versions::current("9.8.7"))
    );
    result.value["value"].clone()
}

fn strings(ids: &[u64]) -> Value {
    ids.iter().map(|id| Value::from(id.to_string())).collect()
}

fn listed_ids(summary: &Value, list: &str) -> Value {
    summary[list]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].clone())
        .collect()
}

#[tokio::test]
async fn inspect_perceives_the_unassigned_sn2_scheme_as_one_balanced_step() {
    let text = include_str!("fixtures/sn2.rsk");
    let doc = Document::from_native_file(text.as_bytes()).unwrap();
    assert!(doc.reactions.is_empty());
    let preview = crate::reactions::preview(&doc, 7).unwrap();
    assert_eq!(preview.reactants.len(), 2);
    assert_eq!(preview.products.len(), 2);

    let host = host_with(Budgets::default());
    let imported = host
        .call(call("import", json!({"format": "reshiki", "text": text})))
        .await
        .unwrap();
    assert!(!imported.is_error, "{:?}", imported.value);
    let handle = imported.value["value"]["document"].as_str().unwrap();
    let summary = inspect_ok(&host, handle, Value::Null).await;
    let steps = summary["reactions"].as_array().unwrap();
    assert_eq!(steps.len(), 1, "{steps:?}");
    let step = &steps[0];
    assert_eq!(step["arrow"], "7");
    assert_eq!(step["source"], "inferred");
    assert_eq!(step["stoichiometry"], "2→2");
    assert_eq!(step["balance"]["balanced"], true);
    assert_eq!(step["errors"], json!([]));
    assert_eq!(step["ts_eligible"], false);
    assert_eq!(
        step["ts_reason"],
        "Atom map: 0 of 6 heavy atoms. Map every heavy atom first. The app can propose an atom map for review."
    );
    for (entry, formula, charge, ids) in [
        (&step["reactants"][0], "Cl", -1, &[1][..]),
        (&step["reactants"][1], "CH3Br", 0, &[2, 3][..]),
        (&step["products"][0], "CH3Cl", 0, &[4, 5][..]),
        (&step["products"][1], "Br", -1, &[6][..]),
    ] {
        assert_eq!(entry["formula"], formula);
        assert_eq!(entry["charge"], charge);
        assert_eq!(entry["unpaired_electrons"], 0);
        assert_eq!(entry["atoms"], strings(ids));
    }
    assert_eq!(summary["counts"]["reactions"], 0);
    let arrow_only = inspect_ok(&host, handle, strings(&[7])).await;
    assert_eq!(arrow_only["reactions"], json!([]));
    let unchanged = inspect_ok(&host, handle, Value::Null).await;
    assert_eq!(unchanged["revision"], summary["revision"]);
    assert_eq!(unchanged["reactions"], summary["reactions"]);
}

#[tokio::test]
async fn inspect_reports_a_drawn_transition_state_once_with_both_arrow_ids() {
    let bytes = include_bytes!(
        "../../../../../tests/fixtures/transition-state-endpoints/sn2-chloride-bromomethane.rsk"
    );
    let mut doc = Document::from_native_file(bytes).unwrap();
    let incoming = doc.reactions.remove(0);
    let mut outgoing = incoming.clone();
    outgoing.arrow = 20;
    let previews = crate::reactions::Previews::new(&doc);
    let halves = vec![previews.raw(20).unwrap(), previews.raw(19).unwrap()];
    for links in [vec![], halves, vec![outgoing, incoming]] {
        let assigned = !links.is_empty();
        doc.reactions = links;
        let (host, handle) = hosting(doc.clone(), Budgets::default());
        let summary = inspect_ok(&host, &handle, Value::Null).await;
        assert_eq!(summary["counts"]["reactions"], doc.reactions.len());
        let steps = summary["reactions"].as_array().unwrap();
        assert_eq!(steps.len(), 1, "{steps:?}");
        let step = &steps[0];
        assert_eq!(step["arrow"], "19");
        assert_eq!(
            step["source"],
            if assigned { "assigned" } else { "inferred" }
        );
        assert_eq!(step["stoichiometry"], "2→2");
        assert_eq!(step["balance"]["balanced"], true);
        assert_eq!(step["errors"], json!([]));
        let ts = &step["transition_state"];
        assert_eq!(ts["incoming"], "19");
        assert_eq!(ts["outgoing"], "20");
        assert_eq!(ts["bracket"], "25");
        assert_eq!(ts["charge"], -1);
        assert_eq!(ts["formula"], "CH3BrCl");
        assert_eq!(ts["partial_bonds"].as_array().unwrap().len(), 2);
        assert!(ts["partial_bonds"][0][0].is_string());
        let selected = inspect_ok(&host, &handle, strings(&[19])).await;
        assert_eq!(selected["reactions"], json!([]));

        // A conflicting bracket outside the selection must not leak its
        // charge or make either half of the step reappear in the result.
        let mut conflict = doc.clone();
        conflict
            .graphics
            .iter_mut()
            .find(|g| g.id == 25)
            .unwrap()
            .superscript = Some("‡+".into());
        let ids: Vec<_> = conflict.object_ids().filter(|&id| id != 25).collect();
        let (host, handle) = hosting(conflict, Budgets::default());
        let selected = inspect_ok(&host, &handle, strings(&ids)).await;
        assert_eq!(selected["reactions"], json!([]));
        let full = inspect_ok(&host, &handle, Value::Null).await;
        assert!(
            full["reactions"][0]["errors"][0]
                .as_str()
                .unwrap()
                .contains("charge")
        );
    }
}

#[tokio::test]
async fn inspect_reports_balance_errors_and_ignores_electron_flow_arrows() {
    let mut doc = Document::from_native_file(include_bytes!("fixtures/sn2.rsk")).unwrap();
    let chlorine = doc.add_atom("Cl", Point::new(390., 0.));
    doc.atom_mut(chlorine).unwrap().no_implicit = true;
    let mut flow = doc.arrows[0].clone();
    flow.id = doc.next_id();
    flow.kind = "curved".into();
    flow.start.y += 100.;
    flow.end.y += 100.;
    doc.arrows.push(flow);
    let pointer = doc.next_id();
    doc.arrows.push(Arrow::new(
        pointer,
        Point::new(0., 200.),
        Point::new(70., 200.),
        Default::default(),
        Default::default(),
    ));
    let (host, handle) = hosting(doc, Budgets::default());
    let summary = inspect_ok(&host, &handle, Value::Null).await;
    assert_eq!(summary["counts"]["arrows"], 3);
    assert_eq!(summary["counts"]["reactions"], 0);
    assert_eq!(summary["reactions"].as_array().unwrap().len(), 1);
    let step = &summary["reactions"][0];
    assert_eq!(
        step["balance"],
        json!({
            "balanced": false, "mass_balanced": false, "charge_balanced": true,
        })
    );
    let message = "Products have one more Cl relative to reactants";
    assert_eq!(step["errors"], json!([message]));
    assert_eq!(step["ts_reason"], message);
}

#[tokio::test]
async fn inspect_reports_a_mapped_radical_recombination_and_its_reagent() {
    let mut doc = Document::default();
    let mut carbon = |x, map_num, radical_electrons| {
        let id = doc.add_atom("C", Point::new(x, 0.));
        let atom = doc.atom_mut(id).unwrap();
        atom.map_num = map_num;
        atom.radical_electrons = radical_electrons;
        atom.explicit_h = 3;
        atom.no_implicit = true;
        id
    };
    let a = carbon(-170., 1, 1);
    let b = carbon(-90., 2, 1);
    let c = carbon(90., 1, 0);
    let d = carbon(132., 2, 0);
    doc.add_bond(c, d, 1, "plain");
    let agent = doc.add_atom("O", Point::new(0., -24.));
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(-42., 0.),
        Point::new(42., 0.),
        Default::default(),
        Default::default(),
    ));
    let (host, handle) = hosting(doc.clone(), Budgets::default());
    let summary = inspect_ok(&host, &handle, Value::Null).await;
    let step = &summary["reactions"][0];
    assert_eq!(step["reactants"][0]["atoms"], strings(&[a]));
    assert_eq!(step["reactants"][1]["atoms"], strings(&[b]));
    assert_eq!(step["reactants"][0]["unpaired_electrons"], 1);
    assert_eq!(step["agents"][0]["atoms"], strings(&[agent]));
    assert_eq!(step["agents"][0]["formula"], "H2O");
    assert_eq!(step["products"][0]["formula"], "C2H6");
    assert_eq!(step["stoichiometry"], "2→1");
    assert_eq!(step["balance"]["balanced"], true);
    assert_eq!(step["ts_eligible"], true);
    assert_eq!(step["ts_reason"], Value::Null);

    for atom in &mut doc.atoms {
        atom.map_num = 0;
    }
    let (host, handle) = hosting(doc, Budgets::default());
    let summary = inspect_ok(&host, &handle, Value::Null).await;
    let step = &summary["reactions"][0];
    assert_eq!(step["ts_eligible"], false);
    assert!(
        step["ts_reason"]
            .as_str()
            .unwrap()
            .contains("The app can propose an atom map for review.")
    );
}

#[tokio::test]
async fn inspect_reports_the_same_missing_catalyst_as_reaction_review() {
    let mut doc = Document::default();
    let mut carbon = |x, map_num| {
        let id = doc.add_atom("C", Point::new(x, 0.));
        doc.atom_mut(id).unwrap().map_num = map_num;
        id
    };
    let a = carbon(-205., 1);
    let b = carbon(-163., 2);
    let c = carbon(90., 1);
    let d = carbon(132., 2);
    doc.add_bond(a, b, 2, "plain");
    doc.add_bond(c, d, 1, "plain");
    for id in crate::reactions::review::draw_hydrogen(&mut doc) {
        doc.atom_mut(id).unwrap().position.x -= 95.;
    }
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(-30., 0.),
        Point::new(40., 0.),
        Default::default(),
        Default::default(),
    ));
    let (host, handle) = hosting(doc, Budgets::default());
    let summary = inspect_ok(&host, &handle, Value::Null).await;
    let step = &summary["reactions"][0];
    assert_eq!(step["stoichiometry"], "2→1");
    assert_eq!(step["balance"]["balanced"], true);
    assert_eq!(step["ts_eligible"], false);
    assert_eq!(
        step["ts_reason"],
        "Barrier needs the catalyst in the drawing"
    );
}

#[tokio::test]
async fn inspect_blocks_a_search_until_ambiguous_hydrogen_transfers_are_pinned() {
    use crate::reactions::{Participant, Reaction};
    let mut doc = Document::default();
    let mut side = |offset: f32, bonds: &[(usize, usize, u8)]| {
        let atoms: Vec<_> = [
            ("C", 0., 0.),
            ("C", 60., 0.),
            ("O", 0., 30.),
            ("O", 0., -30.),
            ("C", 28., 6.),
            ("C", 45., 6.),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (element, x, y))| {
            let id = doc.add_atom(element, Point::new(offset + x, y));
            doc.atom_mut(id).unwrap().map_num = i as u32 + 1;
            id
        })
        .collect();
        for &(a, b, order) in bonds {
            doc.add_bond(atoms[a], atoms[b], order, "plain");
        }
        Participant {
            atoms,
            coefficient: 1,
        }
    };
    let left = side(
        -150.,
        &[(0, 4, 1), (4, 2, 2), (4, 5, 1), (5, 3, 2), (5, 1, 1)],
    );
    let right = side(
        90.,
        &[(0, 4, 2), (4, 2, 1), (4, 5, 1), (5, 3, 1), (5, 1, 2)],
    );
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(-40., 0.),
        Point::new(40., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut reaction = Reaction::new(arrow);
    reaction.reactants.push(left);
    reaction.products.push(right);
    doc.reactions.push(reaction);
    let (host, handle) = hosting(doc, Budgets::default());
    let summary = inspect_ok(&host, &handle, Value::Null).await;
    let step = &summary["reactions"][0];
    assert_eq!(step["source"], "assigned");
    assert_eq!(step["balance"]["balanced"], true);
    assert_eq!(step["ts_eligible"], false);
    assert_eq!(
        step["ts_reason"],
        crate::reactions::review::HYDROGEN_CHOICE_NOTE
    );
}

/// A 2→2 step whose bond changes all stay inside one reactant, as an allyl
/// bromide 1,3-shift beside a spectator chloride, has no encounter complex
/// to start from, so its search is not offered.
#[tokio::test]
async fn inspect_refuses_a_two_to_two_search_whose_reactants_never_bond() {
    use crate::reactions::{Participant, Reaction};
    let mut doc = Document::default();
    let mut side = |offset: f32, bonds: &[(usize, usize, u8)]| {
        let atoms: Vec<_> = [
            ("C", 0., 0.),
            ("C", 30., 0.),
            ("C", 60., 0.),
            ("Br", 30., 30.),
        ]
        .into_iter()
        .zip([1, 2, 3, 5])
        .map(|((element, x, y), map)| {
            let id = doc.add_atom(element, Point::new(offset + x, y));
            doc.atom_mut(id).unwrap().map_num = map;
            id
        })
        .collect();
        for &(a, b, order) in bonds {
            doc.add_bond(atoms[a], atoms[b], order, "plain");
        }
        let chloride = doc.add_atom("Cl", Point::new(offset + 90., 0.));
        let atom = doc.atom_mut(chloride).unwrap();
        atom.map_num = 4;
        atom.charge = -1;
        [atoms, vec![chloride]].map(|atoms| Participant {
            atoms,
            coefficient: 1,
        })
    };
    let reactants = side(-200., &[(0, 1, 1), (1, 2, 2), (0, 3, 1)]);
    let products = side(100., &[(0, 1, 2), (1, 2, 1), (2, 3, 1)]);
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(-40., 0.),
        Point::new(40., 0.),
        Default::default(),
        Default::default(),
    ));
    let mut reaction = Reaction::new(arrow);
    reaction.reactants = reactants.into();
    reaction.products = products.into();
    doc.reactions.push(reaction);
    let (host, handle) = hosting(doc, Budgets::default());
    let summary = inspect_ok(&host, &handle, Value::Null).await;
    let step = &summary["reactions"][0];
    assert_eq!(step["stoichiometry"], "2→2");
    assert_eq!(step["errors"], json!([]));
    assert_eq!(step["ts_eligible"], false);
    assert_eq!(
        step["ts_reason"],
        "A 2→2 search needs a bond forming between the two reactants"
    );
}

#[tokio::test]
async fn inspect_names_mo_diagrams() {
    use crate::graphics::{Graphic, MoDiagram};
    let mut doc = Document::default();
    let molecule = doc.add_atom("C", Point::default());
    let column = serde_json::from_value(json!({
        "spin": "alpha",
        "label": "",
        "energies_ev": [-10., -5.],
        "occupations": [2., 0.],
        "occupied": 1,
    }))
    .unwrap();
    let id = doc.next_id();
    doc.graphics.push(Graphic::mo_diagram(
        id,
        Point::new(40., 20.),
        Point::new(360., 300.),
        MoDiagram::new(molecule, "0123456789abcdef".into(), vec![column]),
        Default::default(),
    ));
    let (host, handle) = hosting(doc, Budgets::default());
    let summary = inspect_ok(&host, &handle, Value::Null).await;
    assert_eq!(summary["counts"]["graphics"], 1);
    assert_eq!(summary["graphics"][0]["kind"], "mo_diagram");
    assert_eq!(summary["graphics"][0]["picture"], Value::Null);
}

/// The keys numbers appear under, outside the top-level `counts`.
fn numeric_keys(value: &Value, key: &str, found: &mut BTreeSet<String>) {
    match value {
        Value::Number(_) => {
            found.insert(key.to_owned());
        }
        Value::Array(items) => {
            for item in items {
                numeric_keys(item, key, found);
            }
        }
        Value::Object(map) => {
            for (key, value) in map {
                numeric_keys(value, key, found);
            }
        }
        _ => {}
    }
}

#[test]
fn ids_over_the_budget_are_refused_at_decode_time() {
    let budgets = Budgets::default();
    let ids = |n: usize| vec![json!("1"); n];
    let decoded = |n| decode(json!({"document": "doc_1", "ids": ids(n)}), &budgets).map(drop);
    assert_eq!(decoded(budgets.max_ids), Ok(()));
    let error = decoded(budgets.max_ids + 1).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Budget);
    assert_eq!(
        error.message,
        "5001 object IDs were given; at most 5000 are allowed per request"
    );
    // An omitted nullable argument reads as null.
    assert!(decode(json!({"document": "doc_1"}), &budgets).is_ok());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_whole_drawing_is_summarized_with_string_ids() {
    let (mut doc, ids) = everything();
    doc.atom_mut(ids.oxide).unwrap().map_num = 19;
    let (host, handle) = hosting(doc.clone(), Budgets::default());
    let summary = inspect_ok(&host, &handle, Value::Null).await;
    assert_eq!(summary["document"], handle.as_str());
    assert_eq!(summary["revision"], "0");
    assert_eq!(summary["expanded_ids"], Value::Null);
    assert_eq!(summary["truncated"], false);
    assert_eq!(summary["note"], NOTE);
    let (min, max) = doc.bounds();
    assert_eq!(
        summary["bounds"],
        json!({"min": {"x": min.x, "y": min.y}, "max": {"x": max.x, "y": max.y}})
    );
    assert_eq!(
        summary["counts"],
        json!({"atoms": 8, "bonds": 4, "annotations": 1, "arrows": 1, "graphics": 2, "abbreviations": 1, "reactions": 1, "groups": 1})
    );
    let atom_ids: Vec<u64> = doc.atoms.iter().map(|atom| atom.id).collect();
    assert_eq!(listed_ids(&summary, "atoms"), strings(&atom_ids));
    let atom = |id: u64| {
        summary["atoms"]
            .as_array()
            .unwrap()
            .iter()
            .find(|atom| atom["id"].as_str().and_then(|text| text.parse().ok()) == Some(id))
            .unwrap()
            .clone()
    };
    assert_eq!(atom(ids.point)["centroid"], strings(&ids.ring));
    assert_eq!(atom(ids.point)["element"], "*");
    assert_eq!(atom(ids.variable)["variable"], "R");
    assert_eq!(atom(ids.metal)["variable"], Value::Null);
    let oxide = atom(ids.oxide);
    assert_eq!(oxide["map_num"], 19);
    assert_eq!(
        (
            &oxide["charge"],
            &oxide["isotope"],
            &oxide["explicit_h"],
            &oxide["radical_electrons"],
            &oxide["aromatic"],
        ),
        (&json!(-1), &json!(18), &json!(1), &json!(1), &json!(false))
    );
    assert_eq!(
        summary["bonds"][2],
        json!({"a": ids.ring[2].to_string(), "b": ids.ring[0].to_string(), "order": 1, "display": "wedge", "stereo": null, "stereo_atoms": []})
    );
    assert_eq!(
        summary["annotations"],
        json!([{"id": ids.caption.to_string(), "text": "heat", "text_truncated": false, "position": {"x": 100.0, "y": -20.0}}])
    );
    assert_eq!(
        summary["arrows"],
        json!([{"id": ids.arrow.to_string(), "kind": "forward", "start": {"x": 80.0, "y": 0.0}, "end": {"x": 160.0, "y": 0.0}}])
    );
    assert_eq!(
        summary["graphics"],
        json!([
            {"id": ids.picture.to_string(), "kind": "picture", "picture": {"width_pixels": 2, "height_pixels": 1, "embedded": true}},
            {"id": ids.symbol.to_string(), "kind": {"symbol": "plus"}, "picture": null},
        ])
    );
    assert_eq!(
        summary["abbreviations"],
        json!([{"label": "Me", "anchor": ids.methyl.to_string(), "members": [ids.methyl.to_string()]}])
    );
    let mut reactants = ids.ring.to_vec();
    reactants.extend([ids.point, ids.metal]);
    let unsupported = summary["reactions"][0]["errors"][0].as_str().unwrap();
    assert!(unsupported.contains("Multi-center/variable attachment targets"));
    assert_eq!(
        summary["reactions"],
        json!([{
            "arrow": ids.arrow.to_string(),
            "reactants": [{
                "atoms": strings(&reactants), "coefficient": 2,
                "formula": null, "charge": null, "unpaired_electrons": null,
            }],
            "products": [{
                "atoms": [ids.oxide.to_string()], "coefficient": 1,
                "formula": null, "charge": null, "unpaired_electrons": null,
            }],
            "agents": [],
            "annotations": [ids.caption.to_string()],
            "conditions": ["heat"],
            "stoichiometry": null,
            "balance": null,
            "errors": [unsupported],
            "source": "assigned",
            "ts_eligible": null,
            "ts_reason": unsupported,
        }])
    );
    assert_eq!(
        summary["groups"],
        json!([{"id": ids.group.to_string(), "members": strings(&[ids.oxide, ids.variable]), "integral": true}])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_sided_abbreviation_inspection_includes_the_exit_id() {
    let mut doc = Document::default();
    let atoms: Vec<_> = (0..4)
        .map(|i| doc.add_atom("C", Point::new(i as f32 * 42., 0.)))
        .collect();
    for pair in atoms.windows(2) {
        doc.add_bond(pair[0], pair[1], 1, "plain");
    }
    doc.contract(&atoms[1..3], "Link", "").unwrap();
    let (host, handle) = hosting(doc, Budgets::default());
    let summary = inspect_ok(&host, &handle, Value::Null).await;
    assert_eq!(
        summary["abbreviations"],
        json!([{
            "label": "Link",
            "anchor": atoms[1].to_string(),
            "exit": atoms[2].to_string(),
            "members": strings(&atoms[1..3]),
        }])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn numbers_appear_only_under_allowlisted_keys() {
    let mut found = BTreeSet::new();
    let sn2 = Document::from_native_file(include_bytes!("fixtures/sn2.rsk")).unwrap();
    for doc in [everything().0, sn2] {
        let (host, handle) = hosting(doc, Budgets::default());
        let mut summary = inspect_ok(&host, &handle, Value::Null).await;
        let counts = summary.as_object_mut().unwrap().remove("counts").unwrap();
        assert!(counts.as_object().unwrap().values().all(Value::is_u64));
        numeric_keys(&summary, "", &mut found);
    }
    assert_eq!(found, NUMERIC_KEYS.map(str::to_owned).into());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unknown_ids_name_the_first_missing_one() {
    let (doc, ids) = everything();
    let (host, handle) = hosting(doc, Budgets::default());
    let missing = ids.group + 100;
    for (selection, first) in [
        (json!([missing.to_string()]), missing),
        (
            json!([
                ids.oxide.to_string(),
                (missing + 1).to_string(),
                missing.to_string()
            ]),
            missing + 1,
        ),
        // Groups share the ID counter but are not objects.
        (json!([ids.group.to_string()]), ids.group),
    ] {
        let result = inspect_call(&host, &handle, selection).await;
        assert!(result.is_error);
        assert_eq!(
            result.value["error"],
            json!({"code": "unknown_object", "message": format!("Object {first} is not in the drawing"), "retryable": false, "param": "ids"})
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_annotation_only_selection_lists_just_the_annotation() {
    let (doc, ids) = everything();
    let (host, handle) = hosting(doc, Budgets::default());
    let summary = inspect_ok(&host, &handle, strings(&[ids.caption])).await;
    assert_eq!(summary["expanded_ids"], strings(&[ids.caption]));
    assert_eq!(
        summary["counts"],
        json!({"atoms": 0, "bonds": 0, "annotations": 1, "arrows": 0, "graphics": 0, "abbreviations": 0, "reactions": 0, "groups": 0})
    );
    assert_eq!(listed_ids(&summary, "annotations"), strings(&[ids.caption]));
    for list in [
        "atoms",
        "bonds",
        "arrows",
        "graphics",
        "abbreviations",
        "reactions",
        "groups",
    ] {
        assert_eq!(summary[list], json!([]), "{list}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn selections_expand_to_attachment_points_and_whole_abbreviations() {
    let (doc, ids) = everything();
    let (host, handle) = hosting(doc, Budgets::default());
    let mut expected = ids.ring.to_vec();
    expected.push(ids.point);
    // A selected attachment point pulls in its targets.
    let summary = inspect_ok(&host, &handle, strings(&[ids.point])).await;
    assert_eq!(summary["expanded_ids"], strings(&expected));
    assert_eq!(listed_ids(&summary, "atoms"), strings(&expected));
    assert_eq!(summary["counts"]["bonds"], 3);
    // Complete targets carry their attachment point, but not the iron the
    // point is bonded to.
    let summary = inspect_ok(&host, &handle, strings(&ids.ring)).await;
    assert_eq!(summary["expanded_ids"], strings(&expected));
    // A selected member pulls in its whole abbreviation; the reaction and
    // group stay out until all their members are selected.
    let summary = inspect_ok(
        &host,
        &handle,
        strings(&[ids.methyl, ids.oxide, ids.variable]),
    )
    .await;
    assert_eq!(
        summary["expanded_ids"],
        strings(&[ids.oxide, ids.variable, ids.methyl])
    );
    assert_eq!(summary["counts"]["abbreviations"], 1);
    assert_eq!(summary["counts"]["groups"], 1);
    assert_eq!(summary["counts"]["reactions"], 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn listed_objects_are_capped_with_full_counts() {
    let (doc, _) = everything();
    let (host, handle) = hosting(
        doc.clone(),
        Budgets {
            max_inspect_objects: 10,
            ..Budgets::default()
        },
    );
    let summary = inspect_ok(&host, &handle, Value::Null).await;
    assert_eq!(summary["truncated"], true);
    assert_eq!(summary["counts"]["atoms"], 8);
    assert_eq!(summary["counts"]["bonds"], 4);
    assert_eq!(summary["atoms"].as_array().unwrap().len(), 8);
    assert_eq!(summary["bonds"].as_array().unwrap().len(), 2);
    for list in [
        "annotations",
        "arrows",
        "graphics",
        "abbreviations",
        "reactions",
        "groups",
    ] {
        assert_eq!(summary[list], json!([]), "{list}");
    }
    let total = doc.atoms.len()
        + doc.bonds.len()
        + doc.annotations.len()
        + doc.arrows.len()
        + doc.graphics.len()
        + doc.abbreviations.len()
        + doc.reactions.len()
        + doc.groups.len();
    let (host, handle) = hosting(
        doc,
        Budgets {
            max_inspect_objects: total,
            ..Budgets::default()
        },
    );
    let summary = inspect_ok(&host, &handle, Value::Null).await;
    assert_eq!(summary["truncated"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn long_annotation_text_is_cut_by_characters_and_flagged() {
    let (mut doc, ids) = everything();
    let at_limit = doc.next_id();
    let mut caption = doc.annotations[0].clone();
    caption.id = at_limit;
    caption.text = "é".repeat(MAX_TEXT_CHARS);
    doc.annotations.push(caption);
    doc.annotations[0].text = "é".repeat(MAX_TEXT_CHARS + 1);
    let (host, handle) = hosting(doc, Budgets::default());
    let summary = inspect_ok(&host, &handle, strings(&[ids.caption, at_limit])).await;
    for (annotation, truncated) in summary["annotations"]
        .as_array()
        .unwrap()
        .iter()
        .zip([true, false])
    {
        assert_eq!(annotation["text"], "é".repeat(MAX_TEXT_CHARS));
        assert_eq!(annotation["text_truncated"], truncated);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_summary_must_fit_the_output_budget() {
    let (doc, _) = everything();
    let (host, handle) = hosting(
        doc,
        Budgets {
            max_output_bytes: 1_000,
            ..Budgets::default()
        },
    );
    let result = inspect_call(&host, &handle, Value::Null).await;
    assert!(result.is_error);
    assert_eq!(result.value["error"]["code"], "budget");
    let message = result.value["error"]["message"].as_str().unwrap();
    assert!(
        message.ends_with(
            "max_output_bytes allows at most 1000. Pass ids to inspect part of the drawing"
        ),
        "{message}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unknown_handle_is_an_unknown_document() {
    let host = host_with(Budgets::default());
    let result = inspect_call(&host, "doc_0123456789abcdef0123456789abcdef", Value::Null).await;
    assert!(result.is_error);
    assert_eq!(result.value["error"]["code"], "unknown_document");
}

/// S12: the summary's bounds once counted every bond for every atom, so a
/// drawing four times as large took sixteen times as long.
#[test]
fn the_bounds_of_a_bonded_drawing_take_linear_time() {
    // Rows of 300 bonded carbons, as the audit's 45,000-atom drawing.
    let rows = |atoms: u64| {
        let mut doc = Document::default();
        let first = doc.add_atom("C", Point::default());
        let second = doc.add_atom("C", Point::new(42., 0.));
        doc.add_bond(first, second, 1, "plain");
        let (atom, bond) = (doc.atoms[0].clone(), doc.bonds[0].clone());
        // Pushed directly: add_atom and add_bond scan the drawing each time.
        for i in 2..atoms {
            let position = Point::new((i % 300) as f32 * 42., (i / 300) as f32 * 42.);
            doc.atoms.push(Atom {
                id: i + 1,
                position,
                ..atom.clone()
            });
            if i % 300 != 0 {
                doc.bonds.push(Bond {
                    a: i,
                    b: i + 1,
                    ..bond.clone()
                });
            }
        }
        doc
    };
    let fastest = |doc: &Document| {
        (0..3)
            .map(|_| {
                let start = std::time::Instant::now();
                std::hint::black_box(doc.bounds());
                start.elapsed()
            })
            .min()
            .unwrap()
    };
    // From 8,000 atoms the time doubles with the size; below that it grows a
    // little faster as the drawing outgrows the processor's caches.
    let (small, large) = (rows(8_000), rows(32_000));
    // Quadratic time is sixteen times as long on every attempt. Other tests
    // and a busy machine can slow one attempt of a linear one that much, so
    // one attempt in five under ten times is enough.
    let mut times = Vec::new();
    let linear = (0..5).any(|_| {
        let (small, large) = (fastest(&small), fastest(&large));
        times.push((small, large));
        large < small * 10
    });
    assert!(linear, "8,000 and 32,000 atoms took {times:?}");
}
