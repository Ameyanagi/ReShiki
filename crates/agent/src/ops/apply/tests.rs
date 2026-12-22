use super::*;
use crate::{
    attachments,
    document::{Arrow, Point},
    ops::{
        exec::{Barrier, Hooks},
        headless::HeadlessHost,
        host::{Call, ToolHost},
        policy::UNKNOWN_DOCUMENT,
        session::SessionStore,
        store::tests::{Hooked, StoreCall},
        wire::{RequestId, versions_json},
    },
    reactions::{Participant, Reaction},
};
use std::{
    future::Future,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;

/// A generous bound for every wait, so a bug fails instead of hanging.
const BOUND: Duration = Duration::from_secs(60);

const JOINS: &str =
    "This joins separate reaction participants. Clear their reaction roles before joining them.";

const KEY_REUSED: &str = "idempotency_key was already used with different arguments";

fn host() -> HeadlessHost {
    HeadlessHost::new("9.8.7", Budgets::default())
}

fn who() -> Principal {
    Principal::local()
}

fn request() -> RequestId {
    static NEXT: AtomicI64 = AtomicI64::new(1);
    RequestId::Int(NEXT.fetch_add(1, Ordering::Relaxed))
}

fn call_as(id: RequestId, arguments: Value) -> Call {
    Call {
        principal: who(),
        request: id,
        tool: "apply".into(),
        arguments,
        progress: None,
    }
}

fn call(arguments: Value) -> Call {
    call_as(request(), arguments)
}

/// `elements` bonded in a chain along x from `x`, with IDs from 1.
fn chain(elements: &[&str], x: f32) -> Document {
    let mut doc = Document::default();
    let mut previous = None;
    for (i, element) in elements.iter().enumerate() {
        let id = doc.add_atom(element, Point::new(x + 42. * i as f32, 0.));
        if let Some(previous) = previous {
            doc.add_bond(previous, id, 1, "plain");
        }
        previous = Some(id);
    }
    doc
}

/// `doc` with the computed labels a refresh gives it.
fn labeled(mut doc: Document) -> Document {
    atom_labels::clear_computed(&mut doc);
    Refresh::calculate(&doc, &Refresh::default())
        .unwrap()
        .apply(&mut doc);
    doc
}

fn create(host: &HeadlessHost, doc: Document) -> DocHandle {
    host.store()
        .create(&Req::detached(who(), Access::Edit), doc)
        .unwrap()
        .handle
}

fn stored(host: &HeadlessHost, handle: &DocHandle) -> Arc<Document> {
    host.store()
        .snapshot(&Req::detached(who(), Access::Read), handle)
        .unwrap()
        .doc
}

fn revision(host: &HeadlessHost, handle: &DocHandle) -> u64 {
    host.store()
        .snapshot(&Req::detached(who(), Access::Read), handle)
        .unwrap()
        .revision
        .0
}

fn ids_json(ids: &[u64]) -> Value {
    ids.iter().map(|id| Value::from(id.to_string())).collect()
}

fn optional(value: Option<impl ToString>) -> Value {
    value.map_or(Value::Null, |value| Value::from(value.to_string()))
}

fn insert(
    document: &DocHandle,
    source: &DocHandle,
    ids: Option<&[u64]>,
    base: Option<u64>,
    key: Option<&str>,
) -> Value {
    json!({
        "document": document.as_str(),
        "edit": "insert",
        "source": source.as_str(),
        "ids": ids.map_or(Value::Null, ids_json),
        "base_revision": optional(base),
        "idempotency_key": key,
    })
}

fn delete(document: &DocHandle, ids: &[u64], base: u64, key: Option<&str>) -> Value {
    json!({
        "document": document.as_str(),
        "edit": "delete",
        "source": null,
        "ids": ids_json(ids),
        "base_revision": base.to_string(),
        "idempotency_key": key,
    })
}

fn step(document: &DocHandle, edit: &str, base: u64, key: Option<&str>) -> Value {
    json!({
        "document": document.as_str(),
        "edit": edit,
        "source": null,
        "ids": null,
        "base_revision": base.to_string(),
        "idempotency_key": key,
    })
}

fn set(document: &DocHandle, revision: u64, edit: Value) -> Value {
    json!({"document": document, "edit": "set", "base_revision": revision.to_string(), "set": edit})
}

#[test]
fn apply_schema_explains_styles_for_each_bond_order() {
    let schema = schema();
    let style = schema
        .pointer("/$defs/set_target/anyOf/0/properties/style/description")
        .and_then(Value::as_str)
        .expect("the public bond style schema explains the order requirements");
    assert_eq!(
        style,
        "Order 1 allows plain, wedge, hash, wavy, bold, hashed, hollow_wedge. \
         Order 2 allows plain, wavy, bold, dashed. Order 3 allows plain. \
         Order 7 (partial) allows plain, dashed."
    );
}

#[tokio::test]
async fn a_dashed_single_bond_lists_its_styles_and_points_to_order_seven() {
    let host = host();
    let doc = chain(&["C", "C"], 0.);
    let id = create(&host, doc.clone());
    let mut target = json!({"kind": "bond", "a": "1", "b": "2", "order": null, "style": "dashed", "stereo": null});
    let result = host.call(call(set(&id, 0, target.clone()))).await.unwrap();
    assert_eq!(result.value["error"]["code"], "invalid_arguments");
    assert_eq!(result.value["error"]["param"], "set.style");
    assert_eq!(
        result.value["error"]["message"],
        "Unsupported bond appearance for this order. Bond order 1 supports plain, wedge, hash, wavy, bold, hashed, hollow_wedge. \
         For a partial bond, set order to 7."
    );
    assert_eq!(*stored(&host, &id), doc);

    target["order"] = json!(2);
    apply_ok(&host, set(&id, 0, target)).await;
    let edited = stored(&host, &id);
    let bond = &edited.bonds[0];
    assert_eq!((bond.order, bond.display.as_str()), (2, "dashed"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_ligand_preserves_only_valid_neighbor_configurations() {
    use crate::{
        atom_text,
        chemistry::{document::prepare, smiles::write},
        document::AtomStereo,
    };

    let host = host();
    let mut doc = Document::default();
    let center = doc.add_atom("C", Point::default());
    let fluorine = doc.add_atom("F", Point::new(-42., 0.));
    let chlorine = doc.add_atom("Cl", Point::new(21., -36.));
    let oxygen = doc.add_atom("O", Point::new(21., 36.));
    for neighbor in [fluorine, chlorine, oxygen] {
        doc.add_bond(center, neighbor, 1, "plain");
    }
    doc.atom_mut(center).unwrap().stereo = Some(AtomStereo {
        winding: "cw".into(),
        neighbors: vec![fluorine, chlorine, oxygen],
    });

    let oxygen_id = oxygen.to_string();
    for (target, label, stays_chiral) in [
        (
            json!({"kind": "atom", "id": oxygen_id, "element": "Br"}),
            "Br",
            true,
        ),
        (
            json!({"kind": "atom", "id": oxygen_id, "charge": -1}),
            "O-",
            true,
        ),
        (
            json!({"kind": "atom", "id": oxygen_id, "element": "F"}),
            "F",
            false,
        ),
    ] {
        let expected = atom_text::apply(&doc, oxygen, label, atom_text::Mode::Auto).unwrap();
        assert_eq!(
            expected.atom(center).unwrap().stereo.is_some(),
            stays_chiral
        );
        let id = create(&host, doc.clone());
        apply_ok(&host, set(&id, 0, target)).await;
        let edited = stored(&host, &id);
        assert_eq!(
            edited.atom(center).unwrap().stereo,
            expected.atom(center).unwrap().stereo,
            "{label}"
        );
        let prepared = prepare(&edited).unwrap();
        let smiles = write::write(&prepared.state, Default::default()).unwrap();
        assert_eq!(smiles.text.contains('@'), stays_chiral, "{label}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_element_clears_old_radical_and_spin_state() {
    use crate::atom_text;

    let host = host();
    for (radical, singlet, hydrogens) in [(1, false, 3), (2, true, 2)] {
        let mut doc = chain(&["C"], 0.);
        let atom = doc.atom_mut(1).unwrap();
        atom.radical_electrons = radical;
        atom.singlet = singlet;
        atom.explicit_h = hydrogens;
        atom.no_implicit = true;
        let expected = atom_text::apply(&doc, 1, "O", atom_text::Mode::Auto).unwrap();
        let id = create(&host, doc.clone());
        apply_ok(
            &host,
            set(&id, 0, json!({"kind": "atom", "id": "1", "element": "O"})),
        )
        .await;
        let edited = stored(&host, &id);
        let atom = edited.atom(1).unwrap();
        let canvas = expected.atom(1).unwrap();
        assert_eq!(
            (atom.radical_electrons, atom.singlet),
            (canvas.radical_electrons, canvas.singlet)
        );
        assert_eq!(undo_all(&host, &id).await, 1);
        let restored = stored(&host, &id);
        let atom = restored.atom(1).unwrap();
        assert_eq!((atom.radical_electrons, atom.singlet), (radical, singlet));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_map_numbers_are_pinned_through_remap_and_clearing_releases_them() {
    use crate::{
        document::MapOrigin,
        reaction_mapping::{Budget, remap, set_map},
    };

    let host = host();
    let mut doc = Document::default();
    let reactant = doc.add_atom("C", Point::new(0., 0.));
    let unmatched = doc.add_atom("Cl", Point::new(0., 60.));
    let product = doc.add_atom("C", Point::new(240., 0.));
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(60., 0.),
        Point::new(180., 0.),
        Default::default(),
        Default::default(),
    ));
    doc.reactions.push(Reaction {
        arrow,
        reactants: [reactant, unmatched]
            .map(|id| Participant {
                atoms: vec![id],
                coefficient: 1,
            })
            .into(),
        products: vec![Participant {
            atoms: vec![product],
            coefficient: 1,
        }],
        agents: Vec::new(),
        annotations: Vec::new(),
        colors: None,
    });
    // A former counterpart was removed, leaving an unpinned number on Cl.
    let atom = doc.atom_mut(unmatched).unwrap();
    (atom.map_num, atom.map_origin) = (17, MapOrigin::Automatic);
    for number in [71, 17] {
        let expected = set_map(&doc, unmatched, number).unwrap();
        let id = create(&host, doc.clone());
        let target =
            |number| json!({"kind": "atom", "id": unmatched.to_string(), "map_num": number});
        apply_ok(&host, set(&id, 0, target(number))).await;
        let edited = stored(&host, &id);
        let remapped = remap(&edited, arrow, &[], Budget::default())
            .unwrap()
            .apply(&edited, false)
            .unwrap();
        assert_eq!(remapped.atom(unmatched).unwrap().map_num, number);
        assert_eq!(
            edited.atom(unmatched).unwrap().map_origin,
            expected.atom(unmatched).unwrap().map_origin
        );

        apply_ok(&host, set(&id, 1, target(0))).await;
        let cleared = stored(&host, &id);
        let atom = cleared.atom(unmatched).unwrap();
        assert_eq!((atom.map_num, atom.map_origin), (0, MapOrigin::Unspecified));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_order_resets_the_old_bond_appearance() {
    let host = host();
    for (order, display, secondary, next) in [
        (1, "wedge", None, 2),
        (1, "hash", None, 2),
        (1, "hollow_wedge", None, 2),
        (1, "hashed", None, 2),
        (2, "dashed", Some("plain"), 3),
        (2, "wavy", None, 3),
        (1, "wedge", None, 7),
        (7, "dashed", None, 1),
    ] {
        let mut doc = chain(&["C", "C"], 0.);
        doc.add_bond(1, 2, order, display);
        doc.bonds[0].secondary_display = secondary.map(str::to_owned);
        doc.validate().unwrap();
        let id = create(&host, doc);
        apply_ok(
            &host,
            set(
                &id,
                0,
                json!({"kind": "bond", "a": "1", "b": "2", "order": next}),
            ),
        )
        .await;
        let doc = stored(&host, &id);
        let bond = &doc.bonds[0];
        assert_eq!(
            (
                bond.order,
                bond.display.as_str(),
                bond.secondary_display.as_deref()
            ),
            (next, "plain", (next == 7).then_some("dashed"))
        );
        assert_eq!(undo_all(&host, &id).await, 1);
    }
}

#[tokio::test]
async fn mechanism_marks_anchors_and_bracket_are_one_edit() {
    let host = host();
    let mut doc = Document::default();
    let cl = doc.add_atom("Cl", Point::new(0., 0.));
    doc.atom_mut(cl).unwrap().charge = -1;
    let c = doc.add_atom("C", Point::new(145., 0.));
    let br = doc.add_atom("Br", Point::new(187., 0.));
    doc.add_bond(c, br, 1, "plain");
    let original = labeled(doc);
    let id = create(&host, original.clone());
    let edits = json!([
        {"kind":"flow","style":"curved","from":{"atom":"1","side":"right"},"to":"2"},
        {"kind":"flow","style":"fishhook","from":["3","2"],"to":"3"},
        {"kind":"marks","id":"1","lone_pairs":["right"],"partial":null,"show_carbon":null},
        {"kind":"marks","id":"2","lone_pairs":null,"partial":"+","show_carbon":true},
        {"kind":"bracket","around":["2","3"],"superscript":"‡⁻"}
    ]);
    let applied = apply_ok(&host, set(&id, 0, edits)).await;
    let edited = stored(&host, &id);
    assert_eq!(applied["value"]["inserted"], json!(["4", "5", "6"]));
    assert_eq!(edited.arrows[0].kind, "curved");
    assert_eq!(edited.arrows[1].kind, "fishhook");
    assert_eq!(edited.graphics[0].superscript.as_deref(), Some("‡⁻"));
    assert!(
        edited
            .arrows
            .iter()
            .all(|a| a.start_anchor.is_some() && a.end_anchor.is_some())
    );
    let reopened = Document::from_native_file(&edited.file_json().unwrap()).unwrap();
    assert_eq!(reopened.arrows, edited.arrows);
    assert_eq!(undo_all(&host, &id).await, 1);
    assert_eq!(*stored(&host, &id), original);
}

#[tokio::test]
async fn mechanism_reusing_an_erased_labels_id_reports_both_changes() {
    let host = host();
    let mut doc = labeled(chain(&["C", "O"], 0.));
    let label = doc.next_id();
    doc.annotations.push(crate::document::Annotation {
        id: label,
        text: "erase".into(),
        position: Point::new(80., 50.),
        format: Default::default(),
        background: None,
        angle: 0.,
    });
    let id = create(&host, doc.clone());
    let edits = json!([
        {"kind":"text","id":label.to_string(),"text":""},
        {"kind":"bracket","around":["1","2"],"superscript":"‡"}
    ]);
    let applied = apply_ok(&host, set(&id, 0, edits)).await;
    let changed = json!([label.to_string()]);
    assert_eq!(applied["value"]["inserted"], changed);
    assert_eq!(applied["value"]["deleted"], changed);
    assert!(stored(&host, &id).annotations.is_empty());
    assert_eq!(undo_all(&host, &id).await, 1);
    assert_eq!(*stored(&host, &id), doc);
}

#[tokio::test]
async fn invalid_mechanism_anchors_leave_the_drawing_unchanged() {
    let host = host();
    let original = labeled(chain(&["C", "C", "C"], 0.));
    let id = create(&host, original.clone());
    for from in [
        json!("9"),
        json!(["1", "3"]),
        json!({"atom":"1","side":"left"}),
    ] {
        let edits = json!([
            {"kind":"bracket","around":{"rect":[0.,0.,100.,100.]},"superscript":"‡"},
            {"kind":"flow","style":"curved","from":from,"to":"2"}
        ]);
        let result = host.call(call(set(&id, 0, edits))).await.unwrap();
        assert!(result.is_error, "{:?}", result.value);
        assert_eq!(*stored(&host, &id), original);
        assert_eq!(revision(&host, &id), 0);
    }
    for target in [
        json!({"kind":"bracket","around":["1","9"],"superscript":"‡"}),
        json!({"kind":"flow","from":["1","3"],"to":"2","style":"curved"}),
    ] {
        let result = host.call(call(set(&id, 0, target))).await.unwrap();
        assert_eq!(result.value["error"]["code"], "unknown_object");
        assert_eq!(revision(&host, &id), 0);
    }
}

#[tokio::test]
async fn set_partial_bond_styles_match_the_drawing_presets() {
    use crate::bonds::BondPreset;

    let host = host();
    let doc = labeled(chain(&["C", "C"], 0.));
    let id = create(&host, doc.clone());
    for (revision, order, style, preset) in [
        (0, Some(7), "plain", BondPreset::DashedDouble),
        (1, None, "dashed", BondPreset::DoubleDashed),
        (2, None, "plain", BondPreset::DashedDouble),
    ] {
        let target = json!({"kind": "bond", "a": "1", "b": "2", "order": order, "style": style, "stereo": null});
        apply_ok(&host, set(&id, revision, target)).await;
        let edited = stored(&host, &id);
        let bond = &edited.bonds[0];
        assert_eq!(BondPreset::of(bond), Some(preset));
        assert_eq!(bond.secondary_display.as_deref(), preset.parts().2);
        if preset == BondPreset::DashedDouble {
            let xml = crate::exchange::drawing::write(&edited, Default::default()).unwrap();
            assert!(
                xml.contains("Order=\"1.5\"") && xml.contains("Display2=\"Dash\""),
                "{xml}"
            );
        }
    }
    assert_eq!(undo_all(&host, &id).await, 3);
    assert_eq!(*stored(&host, &id), doc);
}

#[tokio::test]
async fn set_partial_bond_validates_style_and_clears_double_bond_stereo() {
    let host = host();
    let mut doc = chain(&["C", "C", "C", "C"], 0.);
    let bond = &mut doc.bonds[1];
    bond.order = 2;
    bond.stereo = Some("e".into());
    bond.stereo_authoritative = true;
    bond.stereo_atoms = vec![1, 4];
    let doc = labeled(doc);
    let id = create(&host, doc.clone());
    let mut target =
        json!({"kind": "bond", "a": "2", "b": "3", "order": 7, "style": "wedge", "stereo": null});
    let result = host.call(call(set(&id, 0, target.clone()))).await.unwrap();
    assert_eq!(result.value["error"]["param"], "set.style");
    target["style"] = json!("dashed");
    target["stereo"] = json!({"value": "e", "atoms": ["1", "4"]});
    let result = host.call(call(set(&id, 0, target.clone()))).await.unwrap();
    assert_eq!(result.value["error"]["param"], "set.stereo");
    assert_eq!(*stored(&host, &id), doc);

    target["stereo"] = Value::Null;
    apply_ok(&host, set(&id, 0, target)).await;
    let edited = stored(&host, &id);
    let bond = &edited.bonds[1];
    assert_eq!((bond.order, bond.display.as_str()), (7, "dashed"));
    assert!(!bond.specifies_stereo());
    assert_eq!(undo_all(&host, &id).await, 1);
    assert_eq!(*stored(&host, &id), doc);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_wavy_clears_captured_stereo_on_the_double_bond_and_its_neighbor() {
    let host = host();
    let mut doc = chain(&["C", "C", "C", "C"], 0.);
    doc.atoms[0].position.y = 24.;
    doc.atoms[3].position.y = -24.;
    let bond = &mut doc.bonds[1];
    bond.order = 2;
    bond.stereo = Some("e".into());
    bond.stereo_authoritative = true;
    bond.stereo_atoms = vec![1, 4];
    assert_eq!(
        crate::chemistry::document::prepare(&doc)
            .unwrap()
            .state
            .metadata
            .bonds[1]
            .stereo,
        3
    );
    for (a, b) in [("1", "2"), ("2", "3")] {
        let id = create(&host, doc.clone());
        apply_ok(
            &host,
            set(
                &id,
                0,
                json!({"kind": "bond", "a": a, "b": b, "style": "wavy"}),
            ),
        )
        .await;
        let edited = stored(&host, &id);
        let bond = &edited.bonds[1];
        assert_eq!(bond.stereo, None, "wavy {a}–{b}");
        assert!(!bond.stereo_authoritative);
        assert!(bond.stereo_atoms.is_empty());
        assert!(
            crate::chemistry::document::prepare(&edited)
                .unwrap()
                .state
                .metadata
                .bonds[1]
                .stereo
                <= 1
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_rejects_collapsed_abbreviation_members_and_attachment_point_atoms() {
    let host = host();
    let mut doc = chain(&["C", "C", "C"], 0.);
    doc.abbreviations
        .push(serde_json::from_value(json!({"label": "Me", "anchor": 1, "members": [1]})).unwrap());
    let point = attachments::add(&mut doc, &[2, 3], attachments::Kind::Variable).unwrap();
    let metal = doc.add_atom("Fe", Point::new(63., 42.));
    doc.add_bond(point, metal, 1, "plain");
    doc.validate().unwrap();
    let id = create(&host, doc.clone());
    for (target, param) in [
        (json!({"kind": "atom", "id": "1", "charge": 1}), "set.id"),
        (
            json!({"kind": "atom", "id": point.to_string(), "charge": 1}),
            "set.id",
        ),
        (
            json!({"kind": "bond", "a": "1", "b": "2", "style": "bold"}),
            "set.a",
        ),
    ] {
        let result = host.call(call(set(&id, 0, target))).await.unwrap();
        assert_eq!(
            result.value["error"]["code"], "invalid_arguments",
            "{:?}",
            result.value
        );
        assert_eq!(result.value["error"]["param"], param);
        assert_eq!(*stored(&host, &id), doc);
    }
    assert_eq!(undo_all(&host, &id).await, 0);
    // Like the GUI, a bond to an attachment point can still be restyled.
    let result = host
        .call(call(set(
            &id,
            0,
            json!({"kind": "bond", "a": metal.to_string(), "b": point.to_string(), "style": "bold"}),
        )))
        .await
        .unwrap();
    assert!(!result.is_error, "{:?}", result.value);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_triple_bond_refuses_excess_valence() {
    let host = host();
    let mut doc = chain(&["C", "C", "C"], 0.);
    let branch = doc.add_atom("C", Point::new(42., 42.));
    doc.add_bond(2, branch, 1, "plain");
    let id = create(&host, doc.clone());
    let result = host
        .call(call(set(
            &id,
            0,
            json!({"kind": "bond", "a": "2", "b": "3", "order": 3}),
        )))
        .await
        .unwrap();
    assert_eq!(
        result.value["error"]["code"], "invalid_arguments",
        "{:?}",
        result.value
    );
    assert_eq!(result.value["error"]["param"], "set.order");
    assert_eq!(
        result.value["error"]["message"],
        "This endpoint would exceed its valence with a triple bond"
    );
    assert_eq!(*stored(&host, &id), doc);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_triple_bond_straightens_its_substituents() {
    let host = host();
    let mut doc = chain(&["C", "C", "C", "C"], 0.);
    doc.atoms[0].position.y = 42.;
    doc.atoms[3].position.y = -42.;
    let id = create(&host, doc.clone());
    apply_ok(
        &host,
        set(
            &id,
            0,
            json!({"kind": "bond", "a": "2", "b": "3", "order": 3}),
        ),
    )
    .await;
    let edited = stored(&host, &id);
    assert_eq!(edited.bonds[1].order, 3);
    assert!(
        edited
            .atoms
            .iter()
            .all(|atom| atom.position.y.abs() < 0.001)
    );
    assert!(edited.atoms[0].position.x < 0.);
    assert!(edited.atoms[3].position.x > 126.);
    assert_eq!(edited.all_ids(), doc.all_ids());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_batch_keeps_requested_stereo_after_straightening_an_alkyne() {
    let host = host();
    let mut doc = chain(&["C", "C", "C", "C", "C", "C"], 0.);
    for (atom, y) in doc.atoms.iter_mut().zip([0., 42., 0., 42., 0., 42.]) {
        atom.position.y = y;
    }
    let id = create(&host, doc.clone());
    apply_ok(
        &host,
        set(
            &id,
            0,
            json!([
                {"kind": "bond", "a": "2", "b": "3", "order": 3},
                {"kind": "bond", "a": "4", "b": "5", "order": 2, "stereo": {"value": "e", "atoms": ["3", "6"]}}
            ]),
        ),
    )
    .await;
    let edited = stored(&host, &id);
    assert_eq!(edited.bond_between(2, 3).unwrap().1.order, 3);
    let (_, bond) = edited.bond_between(4, 5).unwrap();
    assert_eq!(
        (
            bond.order,
            bond.stereo.as_deref(),
            bond.stereo_atoms.as_slice()
        ),
        (2, Some("e"), &[3_u64, 6][..])
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_warns_when_a_crystal_substitution_keeps_the_original_charge() {
    use crate::models3d::{Cell, Model3d, Placed};

    let host = host();
    let mut doc = Document::default();
    let na = doc.add_atom("Na", Point::default());
    let ion = doc.atom_mut(na).unwrap();
    ion.charge = 1;
    ion.no_implicit = true;
    let cell = Cell {
        vectors: [[4., 0., 0.], [0., 4., 0.], [0., 0., 4.]],
        crossing: vec![],
    };
    let model = Model3d::new(
        &doc,
        vec![Placed {
            id: na,
            xyz: [0., 0., 0.],
        }],
        vec![],
        crate::models3d::ForceField::Mmff94s,
    )
    .with_cell(&doc, Some(cell), vec![]);
    doc.models.push(model);
    doc.require_version(crate::document::CRYSTALS);
    doc.validate().unwrap();
    let id = create(&host, doc);
    let result = apply_ok(
        &host,
        set(
            &id,
            0,
            json!({"kind": "atom", "id": na.to_string(), "element": "K"}),
        ),
    )
    .await;
    assert_eq!(stored(&host, &id).atom(na).unwrap().charge, 1);
    assert!(
        result["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| {
                warning["message"]
                    .as_str()
                    .unwrap()
                    .contains("K+: charge kept")
            }),
        "{result}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_oversized_annotation_uses_the_document_text_budget() {
    let host = host();
    let mut doc = Document::default();
    let id = doc.next_id();
    doc.annotations.push(crate::document::Annotation {
        background: None,
        id,
        position: Point::default(),
        text: "before".into(),
        format: Default::default(),
        angle: 23.,
    });
    let handle = create(&host, doc.clone());
    let result = host.call(call(set(&handle, 0, json!({
        "kind": "text", "id": id.to_string(), "text": "é".repeat(crate::document::MAX_ANNOTATION_TEXT / 2 + 1),
    })))).await.unwrap();
    assert_eq!(
        result.value["error"]["code"], "rejected",
        "{:?}",
        result.value
    );
    assert_eq!(
        result.value["error"]["message"],
        "A text box can hold at most 64 KB of text"
    );
    assert_eq!(*stored(&host, &handle), doc);
}

/// The result value of a successful apply.
async fn apply_ok(host: &HeadlessHost, arguments: Value) -> Value {
    let result = host.call(call(arguments)).await.unwrap();
    assert!(!result.is_error, "{:?}", result.value);
    assert!(result.images.is_empty() && result.files.is_empty());
    Value::Object(result.value)
}

/// The error of a failed apply: `(code, message)`.
fn error(result: &ToolResult) -> (String, String) {
    assert!(result.is_error, "{:?}", result.value);
    let error = &result.value["error"];
    (
        error["code"].as_str().unwrap().to_owned(),
        error["message"].as_str().unwrap().to_owned(),
    )
}

async fn apply_err(host: &HeadlessHost, arguments: Value) -> (String, String) {
    error(&host.call(call(arguments)).await.unwrap())
}

/// Undoes until nothing is left and returns how many steps were undone.
async fn undo_all(host: &HeadlessHost, handle: &DocHandle) -> usize {
    let mut steps = 0;
    loop {
        let base = revision(host, handle);
        let undone = apply_ok(host, step(handle, "undo", base, None)).await;
        if undone["value"]["recorded"] == false {
            return steps;
        }
        steps += 1;
    }
}

async fn bounded<F: Future>(future: F) -> F::Output {
    tokio::time::timeout(BOUND, future)
        .await
        .expect("timed out")
}

/// Yields until `condition` holds.
async fn until(mut condition: impl FnMut() -> bool) {
    bounded(async {
        while !condition() {
            tokio::task::yield_now().await;
        }
    })
    .await;
}

/// Waits on a barrier without blocking a runtime worker.
async fn wait(barrier: &Arc<Barrier>) {
    let barrier = barrier.clone();
    tokio::task::spawn_blocking(move || barrier.wait())
        .await
        .unwrap();
}

fn spawn(host: &Arc<HeadlessHost>, call: Call) -> JoinHandle<Result<ToolResult, OpError>> {
    let host = host.clone();
    tokio::spawn(async move { host.call(call).await })
}

/// Both calls' results, once each has parked before its effect.
async fn race(host: &Arc<HeadlessHost>, first: Value, second: Value) -> [ToolResult; 2] {
    host.exec().set_hooks(Hooks {
        before_effect: Some(Arc::new(Barrier::new(2))),
        ..Hooks::default()
    });
    let calls = [spawn(host, call(first)), spawn(host, call(second))];
    let mut results = Vec::new();
    for call in calls {
        results.push(bounded(call).await.unwrap().unwrap());
    }
    host.exec().set_hooks(Hooks::default());
    results.try_into().unwrap()
}

/// Runs `arguments` as request `id` on the host's executor over a [`Hooked`]
/// view of its store.
fn spawn_hooked(
    host: &HeadlessHost,
    id: RequestId,
    arguments: Value,
    hook: impl Fn(StoreCall, &Req) + Send + Sync + 'static,
) -> JoinHandle<Result<ToolResult, OpError>> {
    let decoded = decode(arguments, &Budgets::default(), false).unwrap();
    let store: Arc<dyn Documents> = Arc::new(Hooked {
        inner: host.store().clone(),
        hook: Box::new(move |at, req| {
            hook(at, req);
            Ok(())
        }),
    });
    let exec = host.exec().clone();
    tokio::spawn(async move {
        exec.run(who(), id, None, BOUND, move |ctx| {
            apply(ctx, store, who(), Versions::current("9.8.7"), decoded)
        })
        .await
    })
}

#[tokio::test]
async fn an_injected_store_receives_the_request_context_through_apply() {
    let budgets = Budgets {
        op_deadline: BOUND,
        ..Budgets::default()
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let host = HeadlessHost::with_store(
        "9.8.7",
        budgets.clone(),
        Arc::new(Hooked {
            inner: Arc::new(SessionStore::new(budgets)),
            hook: Box::new({
                let seen = Arc::clone(&seen);
                move |at, req| {
                    seen.lock().unwrap().push((at, req.clone()));
                    Ok(())
                }
            }),
        }),
    );
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C"], 0.));
    seen.lock().unwrap().clear();
    let earliest = Instant::now() + BOUND;
    let applied = apply_ok(&host, insert(&document, &source, None, None, Some("k"))).await;
    let latest = Instant::now() + BOUND;
    assert_eq!(applied["value"]["revision"], "1");

    let seen = seen.lock().unwrap();
    let expected = [
        (StoreCall::Receipt, Access::Edit),
        (StoreCall::Target, Access::Edit),
        (StoreCall::Source, Access::Read),
        (StoreCall::Fits, Access::Edit),
        (StoreCall::Commit, Access::Edit),
    ];
    assert_eq!(seen.len(), expected.len());
    let deadline = seen[0].1.deadline.unwrap();
    assert!((earliest..=latest).contains(&deadline));
    for ((at, req), (call, access)) in seen.iter().zip(expected) {
        assert_eq!((*at, req.access), (call, access));
        assert_eq!(req.who, who());
        assert_eq!(req.deadline, Some(deadline));
        assert!(!req.cancel.is_cancelled());
    }
}

#[tokio::test]
async fn a_busy_store_error_is_returned_without_another_receipt_lookup() {
    let budgets = Budgets::default();
    let inner = Arc::new(SessionStore::new(budgets.clone()));
    let document = inner
        .create(&Req::detached(who(), Access::Edit), chain(&["C"], 0.))
        .unwrap()
        .handle;
    let busy = OpError::new(ErrorKind::Busy, "The drawing is busy").param("document");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let host = HeadlessHost::with_store(
        "9.8.7",
        budgets,
        Arc::new(Hooked {
            inner,
            hook: Box::new({
                let (seen, busy) = (Arc::clone(&seen), busy.clone());
                move |at, _| {
                    seen.lock().unwrap().push(at);
                    if at == StoreCall::Target {
                        return Err(busy.clone());
                    }
                    Ok(())
                }
            }),
        }),
    );
    let result = host
        .call(call(delete(&document, &[1], 0, Some("k"))))
        .await
        .unwrap();
    assert!(result.is_error);
    assert_eq!(result.value["error"], busy.json());
    assert_eq!(
        *seen.lock().unwrap(),
        [StoreCall::Receipt, StoreCall::Target]
    );
}

#[test]
fn decode_checks_the_rules_between_fields() {
    let budgets = Budgets::default();
    let doc = "doc_1";
    let decoded = |arguments: Value| decode(arguments, &budgets, false).map_err(|e| e.message);
    let args = |edit: &str, source: Value, ids: Value, base: Value| json!({"document": doc, "edit": edit, "source": source, "ids": ids, "base_revision": base, "idempotency_key": null});
    let null = Value::Null;
    for (arguments, expected) in [
        (
            args("insert", null.clone(), null.clone(), null.clone()),
            NO_SOURCE,
        ),
        (
            args("delete", json!("doc_2"), json!(["1"]), json!("0")),
            DELETE_SOURCE,
        ),
        (
            args("delete", null.clone(), null.clone(), json!("0")),
            NO_IDS,
        ),
        (args("delete", null.clone(), json!([]), json!("0")), NO_IDS),
        (
            args("undo", json!("doc_2"), null.clone(), json!("0")),
            STEP_ARGUMENTS,
        ),
        (
            args("redo", null.clone(), json!([]), json!("0")),
            STEP_ARGUMENTS,
        ),
        (
            args("insert", json!("doc_2"), json!(["1"]), null.clone()),
            NO_BASE,
        ),
        (
            args("delete", null.clone(), json!(["1"]), null.clone()),
            NO_BASE,
        ),
        (
            args("undo", null.clone(), null.clone(), null.clone()),
            NO_BASE,
        ),
        (
            args("redo", null.clone(), null.clone(), null.clone()),
            NO_BASE,
        ),
    ] {
        assert_eq!(
            decoded(arguments.clone()).unwrap_err(),
            expected,
            "{arguments}"
        );
    }
    // An addition needs no base revision; a guarded edit with one decodes.
    for arguments in [
        args("insert", json!("doc_2"), null.clone(), null.clone()),
        args("insert", json!("doc_2"), json!([]), null.clone()),
        args("insert", json!("doc_2"), json!(["1"]), json!("3")),
        args("delete", null.clone(), json!(["1"]), json!("3")),
        args("undo", null.clone(), null.clone(), json!("3")),
        args("redo", null.clone(), null.clone(), json!("0")),
    ] {
        assert!(decoded(arguments.clone()).is_ok(), "{arguments}");
    }
    let long = json!({"document": doc, "edit": "undo", "source": null, "ids": null, "base_revision": "0", "idempotency_key": "é".repeat(65)});
    assert_eq!(
        decoded(long).unwrap_err(),
        "idempotency_key is 130 bytes; at most 128 are allowed"
    );
}

#[test]
fn the_digest_covers_the_canonical_arguments() {
    let budgets = Budgets::default();
    let key = |arguments: Value| decode(arguments, &budgets, false).unwrap().key;
    let undo = |base: &str| json!({"document": "doc_1", "edit": "undo", "source": null, "ids": null, "base_revision": base, "idempotency_key": "k"});
    let first = key(undo("1")).unwrap();
    assert_eq!(first.key, "k");
    // serde_json sorts object keys, so the order they arrive in is irrelevant.
    let reordered = serde_json::from_str::<Value>(
        r#"{"idempotency_key":"k","base_revision":"1","ids":null,"source":null,"edit":"undo","document":"doc_1"}"#,
    )
    .unwrap();
    assert_eq!(key(reordered), Some(first.clone()));
    assert_ne!(key(undo("2")).unwrap().digest, first.digest);
    let mut unkeyed = undo("1");
    unkeyed["idempotency_key"] = Value::Null;
    assert_eq!(key(unkeyed), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_insert_then_an_undo_restores_the_exact_previous_document() {
    let host = host();
    let base = labeled(chain(&["C", "C"], 0.));
    let document = create(&host, base.clone());
    let source = create(&host, chain(&["C", "O"], 0.));
    let applied = apply_ok(&host, insert(&document, &source, None, None, None)).await;
    let versions = versions_json(&Versions::current("9.8.7"));
    assert_eq!(
        applied,
        json!({
            "value": {
                "effect": "applied",
                "document": document.as_str(),
                "revision": "1",
                "recorded": true,
                "inserted": ["3", "4"],
                "id_remap": [{"source": "1", "inserted": "3"}, {"source": "2", "inserted": "4"}],
                "deleted": [],
            },
            "warnings": [],
            "validation": {"status": "valid"},
            "versions": versions,
        })
    );
    let inserted = stored(&host, &document);
    assert_eq!(inserted.atoms.len(), 4);
    // The source is unchanged.
    assert_eq!(*stored(&host, &source), chain(&["C", "O"], 0.));

    let undone = apply_ok(&host, step(&document, "undo", 1, None)).await;
    assert_eq!(undone["value"]["revision"], "2");
    assert_eq!(undone["value"]["recorded"], true);
    assert_eq!(undone["value"]["inserted"], json!([]));
    assert_eq!(undone["value"]["deleted"], json!([]));
    assert_eq!(*stored(&host, &document), base);
    // The insert was one history step.
    let nothing = apply_ok(&host, step(&document, "undo", 2, None)).await;
    assert_eq!(nothing["value"]["recorded"], false);
    assert_eq!(nothing["value"]["revision"], "2");
    assert_eq!(revision(&host, &document), 2);

    let redone = apply_ok(&host, step(&document, "redo", 2, None)).await;
    assert_eq!(redone["value"]["revision"], "3");
    assert_eq!(stored(&host, &document), inserted);
    let nothing = apply_ok(&host, step(&document, "redo", 3, None)).await;
    assert_eq!(nothing["value"]["recorded"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_insert_refreshes_the_computed_labels() {
    let host = host();
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C", "O"], 0.));
    assert_eq!(stored(&host, &source).atoms[1].label_h, 0);
    apply_ok(&host, insert(&document, &source, None, None, None)).await;
    let doc = stored(&host, &document);
    assert_eq!(doc.atoms[1].element, "O");
    assert_eq!(doc.atoms[1].label_h, 1);
    assert_eq!(*doc, labeled((*doc).clone()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stale_base_revision_changes_nothing() {
    let host = host();
    let document = create(&host, chain(&["C", "C", "C"], 0.));
    let source = create(&host, chain(&["N"], 0.));
    apply_ok(&host, delete(&document, &[3], 0, None)).await;
    let before = stored(&host, &document);
    for arguments in [
        insert(&document, &source, Some(&[1]), Some(0), None),
        delete(&document, &[1], 0, Some("k")),
        set(
            &document,
            0,
            json!({"kind": "atom", "id": "3", "charge": 1}),
        ),
        step(&document, "undo", 0, None),
        step(&document, "redo", 2, None),
    ] {
        let (code, message) = apply_err(&host, arguments).await;
        assert_eq!(code, "stale");
        assert!(
            message.contains("is not the current revision 1"),
            "{message}"
        );
    }
    assert_eq!(revision(&host, &document), 1);
    assert_eq!(stored(&host, &document), before);
    // The stale keyed delete stored no receipt.
    apply_ok(&host, delete(&document, &[1], 1, Some("k"))).await;
    assert_eq!(revision(&host, &document), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_rejects_missing_targets_without_recording_history() {
    let host = host();
    let before = chain(&["C", "N", "O"], 0.);
    let document = create(&host, before.clone());
    for (payload, param) in [
        (json!({"kind": "atom", "id": "17", "charge": 1}), "set.id"),
        (
            json!({"kind": "text", "id": "17", "text": "note"}),
            "set.id",
        ),
        (
            json!({"kind": "bond", "a": "1", "b": "17", "style": "wedge"}),
            "set.b",
        ),
        (
            json!({"kind": "bond", "a": "17", "b": "2", "style": "wedge"}),
            "set.a",
        ),
        (
            json!({"kind": "bond", "a": "1", "b": "3", "style": "wedge"}),
            "set.b",
        ),
        (
            json!({
                "kind": "bond", "a": "1", "b": "2", "order": 2,
                "stereo": {"value": "e", "atoms": ["17", "3"]}
            }),
            "set.stereo.atoms",
        ),
    ] {
        let result = host.call(call(set(&document, 0, payload))).await.unwrap();
        assert!(result.is_error);
        assert_eq!(result.value["error"]["code"], "unknown_object");
        assert_eq!(result.value["error"]["param"], param);
        assert_eq!(result.value["error"]["retryable"], false);
    }
    assert_eq!(*stored(&host, &document), before);
    assert_eq!(revision(&host, &document), 0);
    assert_eq!(undo_all(&host, &document).await, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_set_batch_is_atomic_and_undoes_all_targets_together() {
    let host = host();
    let mut before = labeled(chain(&["C", "C", "C", "O"], 0.));
    before.atoms[0].map_num = 1;
    before.atoms[2].map_num = 2;
    let id = before.next_id();
    before.annotations.push(crate::document::Annotation {
        background: None,
        id,
        position: Point::new(0., 75.),
        text: "before".into(),
        format: Default::default(),
        angle: 0.,
    });
    let document = create(&host, before.clone());
    let targets = vec![
        json!({"kind": "bond", "a": "2", "b": "1", "style": "wedge"}),
        json!({"kind": "bond", "a": "3", "b": "4", "style": "hash"}),
        json!({"kind": "atom", "id": "1", "map_num": 2}),
        json!({"kind": "atom", "id": "3", "map_num": 1}),
        json!({"kind": "text", "id": id.to_string(), "text": " \t\n"}),
    ];
    // Invalid endpoint and snapshot-dependent final map validation both
    // leave the bond edits, text deletion, revision and history untouched.
    let mut invalid = targets.clone();
    invalid.push(json!({"kind": "bond", "a": "2", "b": "17", "style": "wedge"}));
    assert_eq!(
        apply_err(&host, set(&document, 0, json!(invalid))).await.0,
        "unknown_object"
    );
    let mut invalid = targets.clone();
    invalid.remove(3);
    assert_eq!(
        apply_err(&host, set(&document, 0, json!(invalid))).await.0,
        "invalid_arguments"
    );
    for bad in [
        json!({"kind": "bond", "a": "2", "b": "2", "style": "wedge"}),
        json!({"kind": "bond", "a": "2", "b": "3", "order": 0}),
        json!({"kind": "bond", "a": "2", "b": "3", "order": 2, "style": "wedge"}),
        json!({"kind": "text", "id": id.to_string(), "text": "a\u{7}b"}),
    ] {
        assert_eq!(
            apply_err(&host, set(&document, 0, bad)).await.0,
            "invalid_arguments"
        );
    }
    assert_eq!(revision(&host, &document), 0);
    assert_eq!(*stored(&host, &document), before);
    assert_eq!(undo_all(&host, &document).await, 0);

    let applied = apply_ok(&host, set(&document, 0, json!(targets))).await;
    assert_eq!(applied["value"]["revision"], "1");
    assert_eq!(applied["value"]["deleted"], json!([id.to_string()]));
    let changed = stored(&host, &document);
    assert_eq!(changed.all_ids(), vec![1, 2, 3, 4]);
    assert_eq!(changed.bonds[0].a, 2);
    assert_eq!(changed.bonds[0].display, "wedge");
    assert_eq!(changed.bonds[2].display, "hash");
    assert_eq!((changed.atoms[0].map_num, changed.atoms[2].map_num), (2, 1));
    assert_eq!(undo_all(&host, &document).await, 1);
    assert_eq!(*stored(&host, &document), before);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_element_resets_old_charge_and_isotope_and_accepts_explicit_values() {
    let host = host();
    let mut before = chain(&["C", "N"], 0.);
    let nitrogen = &mut before.atoms[1];
    nitrogen.charge = 1;
    nitrogen.isotope = 15;
    nitrogen.explicit_h = 3;
    nitrogen.no_implicit = true;
    let document = create(&host, before.clone());
    for (key, value) in [
        ("charge", json!(16)),
        ("charge", json!(-16)),
        ("isotope", json!(301)),
    ] {
        let mut target = json!({"kind": "atom", "id": "2"});
        target[key] = value;
        assert_eq!(
            apply_err(&host, set(&document, 0, target)).await.0,
            "invalid_arguments"
        );
    }
    assert_eq!(revision(&host, &document), 0);
    apply_ok(
        &host,
        set(
            &document,
            0,
            json!({"kind": "atom", "id": "2", "element": "C"}),
        ),
    )
    .await;
    let changed = stored(&host, &document);
    let carbon = &changed.atoms[1];
    assert_eq!(
        (
            carbon.element.as_str(),
            carbon.charge,
            carbon.isotope,
            carbon.explicit_h
        ),
        ("C", 0, 0, 0)
    );

    let document = create(&host, before);
    let result = apply_ok(
        &host,
        set(
            &document,
            0,
            json!({
                "kind": "atom", "id": "2", "element": "C", "charge": 1, "isotope": 300,
            }),
        ),
    )
    .await;
    let changed = stored(&host, &document);
    let carbon = &changed.atoms[1];
    assert_eq!(
        (carbon.element.as_str(), carbon.charge, carbon.isotope),
        ("C", 1, 300)
    );
    assert!(
        result["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|warning| {
                warning["message"]
                    .as_str()
                    .unwrap()
                    .contains("³⁰⁰C is not a known nuclide")
            })
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn setting_an_existing_value_keeps_the_revision_and_adds_no_history() {
    use crate::{
        arrow_anchors::{Anchor, Target},
        arrows::{ArrowStyle, Preset},
    };

    let host = host();
    let mut before = chain(&["C", "O"], 0.);
    // A saved drawing can have geometry that would settle on its next edit.
    let mut arrow = Arrow::new(
        before.next_id(),
        Point::new(140., 0.),
        Point::new(180., 0.),
        Preset::Forward,
        ArrowStyle::preset(Preset::Forward),
    );
    arrow.start_anchor = Some(Anchor {
        target: Target::Atom { atom: 2 },
        direction: Point::new(1., 0.),
        offset: Point::default(),
        gap: 0.,
    });
    before.arrows.push(arrow);
    let document = create(&host, before.clone());
    let mut args = set(
        &document,
        0,
        json!({"kind": "bond", "a": "1", "b": "2", "style": "plain"}),
    );
    args["idempotency_key"] = json!("unchanged");
    let receipt = apply_ok(&host, args.clone()).await;
    assert_eq!(receipt["value"]["recorded"], false);
    assert_eq!(receipt["value"]["revision"], "0");
    assert_eq!(*stored(&host, &document), before);
    assert_eq!(undo_all(&host, &document).await, 0);

    apply_ok(
        &host,
        set(
            &document,
            0,
            json!({"kind": "atom", "id": "2", "charge": 1}),
        ),
    )
    .await;
    assert_eq!(apply_ok(&host, args).await, receipt);
    assert_eq!(revision(&host, &document), 1);
    assert_eq!(undo_all(&host, &document).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn set_updates_the_requested_atom_bond_and_text_properties() {
    let host = host();
    let mut before = chain(&["F", "C", "C", "Cl"], 0.);
    let atom = before.add_atom("N", Point::new(0., 75.));
    let id = before.next_id();
    before.annotations.push(crate::document::Annotation {
        background: None,
        id,
        position: Point::new(100., 75.),
        text: "before".into(),
        format: Default::default(),
        angle: 0.,
    });
    let document = create(&host, before.clone());
    for (revision, payload) in [
        json!({"kind": "atom", "id": atom.to_string(), "element": "O", "isotope": 18, "charge": -1, "map_num": 9}),
        json!({"kind": "bond", "a": "3", "b": "2", "order": 2, "stereo": {"value": "z", "atoms": ["4", "1"]}}),
        json!({"kind": "text", "id": id.to_string(), "text": "after"}),
    ].into_iter().enumerate() {
        let applied = apply_ok(&host, set(&document, revision as u64, payload)).await;
        assert_eq!(applied["value"]["recorded"], true);
    }
    let changed = stored(&host, &document);
    assert_eq!(changed.all_ids(), before.all_ids());
    let oxygen = changed.atom(atom).unwrap();
    assert_eq!(
        (
            oxygen.element.as_str(),
            oxygen.isotope,
            oxygen.charge,
            oxygen.map_num
        ),
        ("O", 18, -1, 9)
    );
    let (_, bond) = changed.bond_between(2, 3).unwrap();
    assert_eq!(
        (
            bond.order,
            bond.stereo.as_deref(),
            bond.stereo_atoms.as_slice()
        ),
        (2, Some("z"), &[1_u64, 4][..])
    );
    assert_eq!(changed.annotations[0].text, "after");

    apply_ok(&host, set(&document, 3, json!({"kind": "atom", "id": atom.to_string(), "element": "*", "isotope": 0, "charge": 0, "label": "R", "map_num": 0}))).await;
    let changed = stored(&host, &document);
    assert_eq!(
        changed.atom(atom).unwrap().display.variable.as_deref(),
        Some("R")
    );
    apply_ok(
        &host,
        set(
            &document,
            4,
            json!({"kind": "atom", "id": atom.to_string(), "label": ""}),
        ),
    )
    .await;
    assert!(
        stored(&host, &document)
            .atom(atom)
            .unwrap()
            .display
            .variable
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ids_and_handles_are_checked_before_any_change() {
    let host = host();
    let document = create(&host, chain(&["C", "C"], 0.));
    let source = create(&host, chain(&["N"], 0.));
    let empty = create(&host, Document::default());
    let foreign = host
        .store()
        .create(
            &Req::detached(Principal::new("other"), Access::Edit),
            chain(&["O"], 0.),
        )
        .unwrap()
        .handle;
    let (code, message) = apply_err(&host, delete(&document, &[2, 9], 0, None)).await;
    assert_eq!(
        (code.as_str(), message.as_str()),
        ("unknown_object", "Object 9 is not in the drawing")
    );
    let (code, _) = apply_err(&host, insert(&document, &source, Some(&[7]), Some(0), None)).await;
    assert_eq!(code, "unknown_object");
    for (target, source) in [(&document, &foreign), (&foreign, &source)] {
        let (code, message) = apply_err(&host, insert(target, source, None, None, None)).await;
        assert_eq!(
            (code.as_str(), message.as_str()),
            ("unknown_document", UNKNOWN_DOCUMENT)
        );
    }
    let (code, message) = apply_err(&host, insert(&document, &empty, None, None, None)).await;
    assert_eq!(
        (code.as_str(), message.as_str()),
        ("invalid_arguments", "There are no drawing objects to apply")
    );
    assert_eq!(revision(&host, &document), 0);
    assert_eq!(*stored(&host, &document), chain(&["C", "C"], 0.));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn deleting_an_abbreviation_member_deletes_the_whole_abbreviation() {
    let host = host();
    // C-O-C with O-C contracted to OMe; the last carbon is the hidden member.
    let mut doc = chain(&["C", "O", "C"], 0.);
    doc.contract(&[2, 3], "OMe", "MeO").unwrap();
    assert_eq!(doc.abbreviations[0].members, [2, 3]);
    let document = create(&host, doc);
    let deleted = apply_ok(&host, delete(&document, &[3], 0, None)).await;
    assert_eq!(deleted["value"]["deleted"], json!(["2", "3"]));
    assert_eq!(deleted["value"]["inserted"], json!([]));
    let doc = stored(&host, &document);
    assert_eq!(doc.all_ids(), [1]);
    assert!(doc.abbreviations.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn replacing_the_only_or_the_largest_object_reports_the_reused_ids_as_deleted() {
    let host = host();
    let source = create(&host, chain(&["C", "O"], 0.));
    // The only object: the insert starts again from ID 1.
    let only = create(&host, chain(&["N"], 0.));
    let applied = apply_ok(&host, insert(&only, &source, Some(&[1]), Some(0), None)).await;
    assert_eq!(applied["value"]["deleted"], json!(["1"]));
    assert_eq!(applied["value"]["inserted"], json!(["1", "2"]));
    let doc = stored(&host, &only);
    assert_eq!(doc.all_ids(), [1, 2]);
    assert_eq!(doc.atoms[0].element, "C");
    // The largest ID: the insert reuses it.
    let largest = create(&host, chain(&["N", "N", "N"], 0.));
    let applied = apply_ok(&host, insert(&largest, &source, Some(&[3]), Some(0), None)).await;
    assert_eq!(applied["value"]["deleted"], json!(["3"]));
    assert_eq!(applied["value"]["inserted"], json!(["3", "4"]));
    assert_eq!(
        applied["value"]["id_remap"],
        json!([{"source": "1", "inserted": "3"}, {"source": "2", "inserted": "4"}])
    );
    let doc = stored(&host, &largest);
    assert_eq!(doc.all_ids(), [1, 2, 3, 4]);
    assert_eq!(doc.atom(3).unwrap().element, "C");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_same_key_and_arguments_apply_once() {
    let host = host();
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C", "O"], 0.));
    let arguments = insert(&document, &source, None, None, Some("once"));
    let first = apply_ok(&host, arguments.clone()).await;
    let again = apply_ok(&host, arguments).await;
    assert_eq!(first, again);
    assert_eq!(revision(&host, &document), 1);
    assert_eq!(stored(&host, &document).atoms.len(), 2);
    assert_eq!(undo_all(&host, &document).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_applies_with_one_key_commit_once_and_return_equal_results() {
    let host = Arc::new(host());
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C", "O"], 0.));
    let arguments = insert(&document, &source, None, None, Some("once"));
    let [first, second] = race(&host, arguments.clone(), arguments).await;
    assert!(!first.is_error, "{:?}", first.value);
    assert_eq!(first, second);
    assert_eq!(first.value["value"]["revision"], "1");
    assert_eq!(revision(&host, &document), 1);
    assert_eq!(undo_all(&host, &document).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_reused_with_other_arguments_is_invalid_and_changes_nothing() {
    let host = Arc::new(host());
    let carbon = create(&host, chain(&["C"], 0.));
    let nitrogen = create(&host, chain(&["N"], 0.));
    // In sequence.
    let document = create(&host, Document::default());
    apply_ok(&host, insert(&document, &carbon, None, None, Some("k"))).await;
    let (code, message) =
        apply_err(&host, insert(&document, &nitrogen, None, None, Some("k"))).await;
    assert_eq!(
        (code.as_str(), message.as_str()),
        ("invalid_arguments", KEY_REUSED)
    );
    assert_eq!(revision(&host, &document), 1);
    assert_eq!(stored(&host, &document).atoms[0].element, "C");
    // At once: whichever commits second finds the first's receipt.
    let document = create(&host, Document::default());
    let results = race(
        &host,
        insert(&document, &carbon, None, None, Some("k")),
        insert(&document, &nitrogen, None, None, Some("k")),
    )
    .await;
    let failed: Vec<_> = results.iter().filter(|result| result.is_error).collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(
        error(failed[0]),
        ("invalid_arguments".into(), KEY_REUSED.into())
    );
    assert_eq!(revision(&host, &document), 1);
    assert_eq!(stored(&host, &document).atoms.len(), 1);
    assert_eq!(undo_all(&host, &document).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keyed_step_with_nothing_to_step_still_binds_its_key() {
    let host = host();
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C"], 0.));
    let undo = step(&document, "undo", 0, Some("k"));
    let nothing = apply_ok(&host, undo.clone()).await;
    assert_eq!(
        (&nothing["value"]["revision"], &nothing["value"]["recorded"]),
        (&json!("0"), &json!(false))
    );
    let (code, message) = apply_err(&host, insert(&document, &source, None, None, Some("k"))).await;
    assert_eq!(
        (code.as_str(), message.as_str()),
        ("invalid_arguments", KEY_REUSED)
    );
    // After another edit, the retry replays its receipt instead of going
    // stale.
    apply_ok(&host, insert(&document, &source, None, None, None)).await;
    assert_eq!(apply_ok(&host, undo).await, nothing);
    assert_eq!(revision(&host, &document), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn concurrent_unkeyed_inserts_from_one_base_give_exactly_one_stale() {
    let host = Arc::new(host());
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C"], 0.));
    let arguments = insert(&document, &source, None, None, None);
    let results = race(&host, arguments.clone(), arguments).await;
    let codes: Vec<_> = results
        .iter()
        .filter(|result| result.is_error)
        .map(|result| error(result).0)
        .collect();
    assert_eq!(codes, ["stale"]);
    assert_eq!(revision(&host, &document), 1);
    assert_eq!(stored(&host, &document).atoms.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_guarded_undos_from_one_base_give_exactly_one_stale() {
    let host = Arc::new(host());
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C"], 0.));
    for _ in 0..2 {
        apply_ok(&host, insert(&document, &source, None, None, None)).await;
    }
    let undo = step(&document, "undo", 2, None);
    let results = race(&host, undo.clone(), undo).await;
    let codes: Vec<_> = results
        .iter()
        .filter(|result| result.is_error)
        .map(|result| error(result).0)
        .collect();
    assert_eq!(codes, ["stale"]);
    assert_eq!(revision(&host, &document), 3);
    assert_eq!(stored(&host, &document).atoms.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redo_overtaken_by_an_insert_is_stale() {
    let host = host();
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C"], 0.));
    apply_ok(&host, insert(&document, &source, None, None, None)).await;
    apply_ok(&host, step(&document, "undo", 1, None)).await;
    // The redo reads its target, then waits while the insert commits.
    let (read, resume) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    let redo = spawn_hooked(&host, request(), step(&document, "redo", 2, None), {
        let (read, resume) = (read.clone(), resume.clone());
        move |at, _| {
            if at == StoreCall::StepTarget {
                read.wait();
                resume.wait();
            }
        }
    });
    wait(&read).await;
    apply_ok(&host, insert(&document, &source, None, None, None)).await;
    wait(&resume).await;
    let error = bounded(redo).await.unwrap().unwrap_err();
    assert_eq!(error.kind, ErrorKind::Stale);
    assert_eq!(revision(&host, &document), 3);
    assert_eq!(stored(&host, &document).atoms.len(), 1);
}

/// Runs `retry` until it has missed its receipt, then `first` to the end,
/// then the rest of `retry`; their results.
async fn overtaken(
    host: &HeadlessHost,
    retry: Value,
    first: Value,
) -> (Result<ToolResult, OpError>, ToolResult) {
    let (missed, resume) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    let paused = AtomicBool::new(false);
    let retry = spawn_hooked(host, request(), retry, {
        let (missed, resume) = (missed.clone(), resume.clone());
        move |at, _| {
            if at == StoreCall::Receipt && !paused.swap(true, Ordering::Relaxed) {
                missed.wait();
                resume.wait();
            }
        }
    });
    wait(&missed).await;
    let first = host.call(call(first)).await.unwrap();
    wait(&resume).await;
    (bounded(retry).await.unwrap(), first)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_keyed_call_overtaken_after_missing_its_receipt_still_honors_the_key() {
    let host = host();
    let document = create(&host, chain(&["C", "C", "C"], 0.));
    // The same request: the retry replays the first one's receipt instead of
    // finding its base revision stale.
    let arguments = delete(&document, &[3], 0, Some("k"));
    let (retried, first) = overtaken(&host, arguments.clone(), arguments).await;
    assert!(!first.is_error, "{:?}", first.value);
    assert_eq!(retried.unwrap(), first);
    assert_eq!(revision(&host, &document), 1);
    // Other arguments under a used key are invalid, not stale.
    let (retried, first) = overtaken(
        &host,
        step(&document, "undo", 1, Some("u")),
        delete(&document, &[2], 1, Some("u")),
    )
    .await;
    assert!(!first.is_error, "{:?}", first.value);
    let error = retried.unwrap_err();
    assert_eq!(
        (error.kind, error.message.as_str()),
        (ErrorKind::InvalidArguments, KEY_REUSED)
    );
    assert_eq!(revision(&host, &document), 2);
    assert_eq!(undo_all(&host, &document).await, 2);
}

/// A ring, an attachment point over it bonded to iron, and a reaction with
/// the ring as reactant and the point and iron as product. Validation passes,
/// since no bond crosses a participant, but reconciliation follows the point
/// to its ring and finds the two participants joined.
fn latent_join() -> Document {
    let mut doc = Document::default();
    let ring = [
        doc.add_atom("C", Point::new(0., 0.)),
        doc.add_atom("C", Point::new(30., 0.)),
        doc.add_atom("C", Point::new(15., 26.)),
    ];
    doc.add_bond(ring[0], ring[1], 1, "plain");
    doc.add_bond(ring[1], ring[2], 1, "plain");
    doc.add_bond(ring[2], ring[0], 1, "plain");
    let point = attachments::add(&mut doc, &ring, attachments::Kind::MultiCenter).unwrap();
    let iron = doc.add_atom("Fe", Point::new(15., 60.));
    doc.add_bond(point, iron, 1, "plain");
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::new(100., 0.),
        Point::new(240., 0.),
        Default::default(),
        Default::default(),
    ));
    let participant = |atoms: Vec<u64>| Participant {
        atoms,
        coefficient: 1,
    };
    doc.reactions.push(Reaction {
        colors: None,
        arrow,
        reactants: vec![participant(ring.to_vec())],
        products: vec![participant(vec![point, iron])],
        agents: Vec::new(),
        annotations: Vec::new(),
    });
    doc.validate().unwrap();
    doc
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reaction_joining_edit_is_rejected_and_changes_nothing() {
    let host = host();
    let base = latent_join();
    let document = create(&host, base.clone());
    let source = create(&host, chain(&["C"], 0.));
    let result = host
        .call(call(insert(&document, &source, None, None, Some("k"))))
        .await
        .unwrap();
    assert_eq!(error(&result), ("rejected".into(), JOINS.into()));
    assert_eq!(
        result.value["validation"],
        json!({"status": "rejected", "reason": "reactions", "message": JOINS})
    );
    assert_eq!(result.value["value"], Value::Null);
    assert_eq!(revision(&host, &document), 0);
    assert_eq!(*stored(&host, &document), base);
    // A rejection stores no receipt: the same key runs (and fails) again.
    let again = host
        .call(call(insert(&document, &source, None, None, Some("k"))))
        .await
        .unwrap();
    assert_eq!(again, result);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_before_the_effect_changes_nothing() {
    let host = host();
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C", "O"], 0.));
    let arguments = insert(&document, &source, None, None, Some("k"));
    let id = request();
    let source_cancelled = Arc::new(AtomicBool::new(false));
    // The cancel lands after the first receipt lookup, while preparation
    // continues to the insert's source snapshot in the same blocking job.
    let cancelled = spawn_hooked(&host, id.clone(), arguments.clone(), {
        let (exec, id) = (host.exec().clone(), id.clone());
        let source_cancelled = Arc::clone(&source_cancelled);
        move |at, req| match at {
            StoreCall::Receipt => exec.cancel(&who(), &id),
            StoreCall::Source => {
                source_cancelled.store(req.cancel.is_cancelled(), Ordering::Relaxed);
            }
            _ => {}
        }
    });
    let error = bounded(cancelled).await.unwrap().unwrap_err();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert!(source_cancelled.load(Ordering::Relaxed));
    assert_eq!(revision(&host, &document), 0);
    assert!(stored(&host, &document).atoms.is_empty());
    // No receipt was stored, so the retry applies.
    let applied = apply_ok(&host, arguments).await;
    assert_eq!(applied["value"]["revision"], "1");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_parked_after_the_effect_keeps_the_change_and_replays_its_receipt() {
    let host = Arc::new(host());
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C", "O"], 0.));
    let arguments = insert(&document, &source, None, None, Some("k"));
    let (before, after) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    host.exec().set_hooks(Hooks {
        before_effect: Some(before.clone()),
        after_effect: Some(after.clone()),
        ..Hooks::default()
    });
    let id = request();
    let applying = spawn(&host, call_as(id.clone(), arguments.clone()));
    wait(&before).await;
    until(|| revision(&host, &document) == 1).await;
    host.cancel(&who(), &id);
    wait(&after).await;
    let error = bounded(applying).await.unwrap().unwrap_err();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    host.exec().set_hooks(Hooks::default());
    // The change stands, and the same key replays it.
    assert_eq!(stored(&host, &document).atoms.len(), 2);
    let replayed = apply_ok(&host, arguments).await;
    assert_eq!(replayed["value"]["revision"], "1");
    assert_eq!(replayed["value"]["recorded"], true);
    assert_eq!(replayed["value"]["inserted"], json!(["1", "2"]));
    assert_eq!(revision(&host, &document), 1);
    assert_eq!(undo_all(&host, &document).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_deadline_that_passes_after_the_effect_still_returns_the_result() {
    // Long enough for the stage before the effect, which takes milliseconds.
    let deadline = Duration::from_secs(2);
    let host = Arc::new(HeadlessHost::new(
        "9.8.7",
        Budgets {
            op_deadline: deadline,
            ..Budgets::default()
        },
    ));
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C"], 0.));
    let (before, after) = (Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    host.exec().set_hooks(Hooks {
        before_effect: Some(before.clone()),
        after_effect: Some(after.clone()),
        ..Hooks::default()
    });
    let applying = spawn(&host, call(insert(&document, &source, None, None, None)));
    wait(&before).await;
    // The call was admitted before it reached the effect, so its deadline
    // has passed once this wait ends; it is parked after the effect by then.
    let committed = Instant::now();
    tokio::time::sleep(deadline).await;
    assert!(committed.elapsed() >= deadline);
    wait(&after).await;
    let result = bounded(applying).await.unwrap().unwrap();
    assert!(!result.is_error, "{:?}", result.value);
    assert_eq!(result.value["value"]["revision"], "1");
    assert_eq!(revision(&host, &document), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_history_keeps_history_depth_undo_steps() {
    let host = HeadlessHost::new(
        "9.8.7",
        Budgets {
            history_depth: 2,
            ..Budgets::default()
        },
    );
    let document = create(&host, Document::default());
    let source = create(&host, chain(&["C"], 0.));
    for _ in 0..4 {
        apply_ok(&host, insert(&document, &source, None, None, None)).await;
    }
    assert_eq!(undo_all(&host, &document).await, 2);
    assert_eq!(stored(&host, &document).atoms.len(), 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replacement_that_changes_nothing_fits_a_full_session() {
    // One atom weighs 2, all the session may hold.
    let host = HeadlessHost::new(
        "9.8.7",
        Budgets {
            max_session_weight: 2,
            ..Budgets::default()
        },
    );
    let document = create(&host, chain(&["C"], 0.));
    // The atom replaced by a copy of the drawing itself, where it was.
    let same = apply_ok(
        &host,
        insert(&document, &document, Some(&[1]), Some(0), None),
    )
    .await;
    assert_eq!(
        (&same["value"]["revision"], &same["value"]["recorded"]),
        (&json!("0"), &json!(false))
    );
    assert_eq!(*stored(&host, &document), chain(&["C"], 0.));
    // An edit that records a step still needs room for its undo frame.
    let (code, _) = apply_err(&host, delete(&document, &[1], 0, None)).await;
    assert_eq!(code, "budget");
}

/// S11: an edit over a budget is refused in the stage before the effect,
/// ahead of reconciliation and the label precompute, not at the commit.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_over_a_budget_is_refused_before_the_commit() {
    for budgets in [
        // The source's five objects are all a drawing may hold.
        Budgets {
            max_objects: 5,
            ..Budgets::default()
        },
        // The target weighs 4 and the source 6, which leaves no room for
        // the edited drawing's 9.
        Budgets {
            max_session_weight: 14,
            ..Budgets::default()
        },
        // Room for the edited drawing, but not for the undo frame of 4 that
        // the edit also keeps: 6 + 9 + 4 = 19.
        Budgets {
            max_session_weight: 16,
            ..Budgets::default()
        },
        Budgets {
            max_session_weight: 18,
            ..Budgets::default()
        },
    ] {
        let host = HeadlessHost::new("9.8.7", budgets);
        let document = create(&host, chain(&["C", "C"], 0.));
        let source = create(&host, chain(&["C", "C", "C"], 5.));
        let committed = Arc::new(AtomicBool::new(false));
        let applying = spawn_hooked(
            &host,
            request(),
            insert(&document, &source, None, Some(0), None),
            {
                let committed = committed.clone();
                move |at, _| {
                    if at == StoreCall::Commit {
                        committed.store(true, Ordering::Relaxed);
                    }
                }
            },
        );
        let error = bounded(applying).await.unwrap().unwrap_err();
        assert_eq!(error.kind, ErrorKind::Budget);
        assert!(!committed.load(Ordering::Relaxed), "{}", error.message);
        assert_eq!(revision(&host, &document), 0);
    }
    // With room for all three, the edit is applied.
    let host = HeadlessHost::new(
        "9.8.7",
        Budgets {
            max_session_weight: 19,
            ..Budgets::default()
        },
    );
    let document = create(&host, chain(&["C", "C"], 0.));
    let source = create(&host, chain(&["C", "C", "C"], 5.));
    apply_ok(&host, insert(&document, &source, None, Some(0), None)).await;
    assert_eq!(revision(&host, &document), 1);
}
