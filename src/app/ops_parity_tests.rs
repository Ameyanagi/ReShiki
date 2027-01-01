//! The operation API's GUI-free paths (reshiki_agent::ops) against the app's
//! own paths for the same input.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use reshiki_agent::ops::import::finalize;

const AROMATIC_CDXML: &str = include_str!("../../tests/fixtures/aromatic-circle-native.cdxml");
const ABBREVIATIONS_CDX: &[u8] = include_bytes!("../../tests/fixtures/abbreviations-native.cdx");

fn import(format: &str, text: &str) -> Response {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(LocalEngine::default().request(Request::import(format, text)))
        .unwrap()
}

#[test]
fn ops_import_finalizes_a_response_as_the_app_applies_it_to_a_new_drawing() {
    let cdx = STANDARD.encode(ABBREVIATIONS_CDX);
    for (format, text) in [
        ("smiles", "CCO"),
        // Stereocenters carry computed CIP labels that must survive.
        ("smiles", "N[C@@H](C)C(=O)O"),
        ("rsmi", "CCO>>CC=O"),
        ("cdxml", AROMATIC_CDXML),
        ("cdx", cdx.as_str()),
    ] {
        let response = import(format, text);
        let ops = finalize(response.document.as_ref().unwrap()).unwrap();
        let (mut app, _) = App::new();
        let revision = app.tab.revision;
        let _ = app.engine_done(revision, Job::Import, Ok(response));
        assert!(!app.error, "{format}: {}", app.status);
        assert_eq!(app.tab.doc, ops, "{format}");
    }
}

/// C-O-C where the O and its first C are the abbreviation OMe, plus a caption,
/// and a three-carbon ring under a multi-center attachment point bonded to
/// iron: `(doc, [member, anchor, outside, caption], ring, point)`.
fn analysis_drawing() -> (Document, [u64; 4], Vec<u64>, u64) {
    use reshiki::{attachments, document::Annotation};
    let mut doc = Document::default();
    let member = doc.add_atom("C", Point::default());
    let anchor = doc.add_atom("O", Point::new(42., 0.));
    let outside = doc.add_atom("C", Point::new(84., 0.));
    doc.add_bond(member, anchor, 1, "plain");
    doc.add_bond(anchor, outside, 1, "plain");
    doc.contract(&[anchor, member], "OMe", "MeO").unwrap();
    let caption = doc.next_id();
    doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: caption,
        position: Point::new(0., 60.),
        text: "ether".into(),
        format: Default::default(),
    });
    let ring = vec![
        doc.add_atom("C", Point::new(200., 0.)),
        doc.add_atom("C", Point::new(230., 0.)),
        doc.add_atom("C", Point::new(215., 26.)),
    ];
    doc.add_bond(ring[0], ring[1], 1, "plain");
    doc.add_bond(ring[1], ring[2], 1, "plain");
    doc.add_bond(ring[2], ring[0], 1, "plain");
    let point = attachments::add(&mut doc, &ring, attachments::Kind::MultiCenter).unwrap();
    let iron = doc.add_atom("Fe", Point::new(215., 60.));
    doc.add_bond(point, iron, 1, "plain");
    (doc, [member, anchor, outside, caption], ring, point)
}

#[test]
fn ops_analyze_cuts_out_a_selection_as_the_app_property_document() {
    use reshiki_agent::ops::{analyze, wire::ObjectId};
    let (doc, [member, anchor, outside, caption], ring, point) = analysis_drawing();
    for selected in [
        // A member pulls in its whole abbreviation; the caption has no atom.
        vec![member, caption],
        vec![outside, anchor],
        // Complete targets carry their attachment point into the drawing.
        ring.clone(),
        vec![point],
        doc.atoms.iter().map(|atom| atom.id).collect(),
    ] {
        let (mut app, _) = App::new();
        app.tab.doc = doc.clone();
        app.tab.selected = selected.clone();
        let ids: Vec<ObjectId> = selected.iter().copied().map(ObjectId).collect();
        let part = analyze::part(&doc, Some(&ids)).unwrap();
        let key = app.property_request_key();
        assert_eq!(part.doc, app.property_document(&key), "{selected:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ops_export_details_match_the_app_figure_export() {
    use reshiki_agent::ops::{
        budget::Budgets,
        headless::HeadlessHost,
        host::{Call, ToolHost},
        wire::{Principal, RequestId},
    };
    // The aromatic five-ring stays unresolved, so both figures carry the
    // preparation notice after any PNG size.
    let mut doc = Document::default();
    editing::ring(&mut doc, Point::default(), 5, true, 42.);
    let native = String::from_utf8(doc.file_json().unwrap()).unwrap();
    let host = HeadlessHost::new(
        "9.8.7",
        Budgets {
            export_png_pixels: reshiki::export::FILE_PIXELS,
            ..Budgets::default()
        },
    );
    let call = |id, tool: &str, arguments| Call {
        principal: Principal::local(),
        request: RequestId::Int(id),
        tool: tool.into(),
        arguments,
        progress: None,
    };
    let imported = host
        .call(call(
            1,
            "import",
            serde_json::json!({"format": "reshiki", "text": native}),
        ))
        .await
        .unwrap();
    assert!(!imported.is_error, "{:?}", imported.value);
    let handle = imported.value["value"]["document"].clone();
    // Outlined SVG (the default) is the app's SVG export with Keep text
    // editable off, which renders as SVG for Office.
    for (id, format, svg_text, app_format) in [
        (2, "png", None, "png"),
        (3, "svg", Some("live"), "svg"),
        (4, "svg", None, "svg-office"),
    ] {
        let exported = host
            .call(call(
                id,
                "export",
                serde_json::json!({
                    "document": handle,
                    "format": format,
                    "pages": null,
                    "svg_text": svg_text,
                }),
            ))
            .await
            .unwrap();
        assert!(!exported.is_error, "{format}: {:?}", exported.value);
        let warnings: Vec<String> = exported.value["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|warning| warning["message"].as_str().unwrap().to_owned())
            .collect();
        // The app opens the same native file and exports it with FILE_PIXELS.
        let app = reshiki::export::publication(
            &LocalEngine::default(),
            Document::from_native_file(native.as_bytes()).unwrap(),
            app_format,
            false,
            false,
            reshiki::export::Background::Canvas,
            reshiki::style::DEFAULT.png_dpi,
            reshiki::export::FILE_PIXELS,
        )
        .await
        .unwrap();
        assert_eq!(warnings, app.details, "{app_format}");
        assert_eq!(warnings.len(), if format == "png" { 2 } else { 1 });
        assert!(exported.files[0].bytes == app.bytes, "{app_format}");
    }
}

#[test]
fn ops_compose_settings_follow_the_app_drawing_defaults() {
    use reshiki_agent::DrawingSettings;
    let mut style = reshiki::style::DrawingStyle::default();
    style.set_bond_length(18.);
    style.font_family = "Helvetica".into();
    style.font_size_pt = 12.;
    style.line_width_pt = 1.;
    let (mut app, _) = App::new();
    let defaults = DrawingSettings::for_document(&app.tab.doc);
    app.tab.doc.drawing_style = style;
    app.tab.doc.atom_labels.stereo = !app.tab.doc.atom_labels.stereo;
    app.sync_drawing_defaults();
    let settings = DrawingSettings::for_document(&app.tab.doc);
    assert_eq!(settings.bond_length, app.tab.bond_drawing.length);
    assert_eq!(settings.format, app.tab.caption_format);
    assert_eq!(settings.arrow_style, app.tab.arrows.style);
    assert_eq!(settings.drawing_style, app.tab.doc.drawing_style);
    assert_eq!(settings.labels, app.tab.doc.atom_labels);
    // Every derived field changed, so none matches by default alone.
    assert_ne!(settings.bond_length, defaults.bond_length);
    assert_ne!(settings.format, defaults.format);
    assert_ne!(settings.arrow_style, defaults.arrow_style);
    assert_ne!(settings.labels, defaults.labels);
}

/// The apply results of the operation API, read back from its session store.
mod apply {
    use super::*;
    use reshiki::{
        arrow_anchors::{Anchor, Target},
        arrows::{ArrowStyle, Preset},
        atom_labels::{HydrogenPosition, refresh::Refresh},
        document::Arrow,
    };
    use reshiki_agent::ops::{
        budget::Budgets,
        headless::HeadlessHost,
        host::{Call, ToolHost},
        policy::Access,
        store::Req,
        wire::{DocHandle, Principal, RequestId},
    };
    use serde_json::{Value, json};
    use std::sync::atomic::{AtomicI64, Ordering};

    async fn call(host: &HeadlessHost, tool: &str, arguments: Value) -> Value {
        static NEXT: AtomicI64 = AtomicI64::new(1);
        let result = host
            .call(Call {
                principal: Principal::local(),
                request: RequestId::Int(NEXT.fetch_add(1, Ordering::Relaxed)),
                tool: tool.into(),
                arguments,
                progress: None,
            })
            .await
            .unwrap();
        assert!(!result.is_error, "{tool}: {:?}", result.value);
        Value::Object(result.value)
    }

    #[cfg(not(feature = "desktop-lite"))]
    async fn import(host: &HeadlessHost, native: &str) -> DocHandle {
        let imported = call(host, "import", json!({"format": "reshiki", "text": native})).await;
        DocHandle::new(imported["value"]["document"].as_str().unwrap()).unwrap()
    }

    fn stored(host: &HeadlessHost, handle: &DocHandle) -> (Document, String) {
        let snapshot = host
            .store()
            .snapshot(&Req::detached(Principal::local(), Access::Read), handle)
            .unwrap();
        ((*snapshot.doc).clone(), snapshot.revision.to_string())
    }

    /// The document's undo and redo frames, counted by stepping through them
    /// with apply: none to redo, then every undo.
    async fn frames(host: &HeadlessHost, handle: &DocHandle) -> usize {
        let step = |edit: &str, base: String| json!({"document": handle.as_str(), "edit": edit, "source": null, "ids": null, "base_revision": base, "idempotency_key": null});
        let redone = call(host, "apply", step("redo", stored(host, handle).1)).await;
        assert_eq!(redone["value"]["recorded"], false);
        let mut frames = 0;
        loop {
            let undone = call(host, "apply", step("undo", stored(host, handle).1)).await;
            if undone["value"]["recorded"] == false {
                return frames;
            }
            frames += 1;
        }
    }

    /// The app applies a draft and refreshes its labels as the event loop
    /// would: the label task runs to completion before anything else.
    #[cfg(not(feature = "desktop-lite"))]
    async fn app_apply(base: &Document, fragment: &Document, replace: Vec<u64>) -> App {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = base.clone();
        app.assistant.draft = Some(assistant::Draft {
            proposal: Default::default(),
            fragment: fragment.clone(),
            review: Default::default(),
            revision: app.tab.revision,
            epoch: app.tab.file_epoch,
            replace,
        });
        let _ = app.assistant_action(assistant::Action::Apply);
        assert!(app.assistant.draft.is_none(), "The draft was not applied");
        finish_label_refresh(&mut app).await;
        app
    }

    async fn finish_label_refresh(app: &mut App) {
        use iced::futures::StreamExt;
        let mut labels = iced_runtime::task::into_stream(app.start_label_refresh())
            .expect("The chemistry changed, so a label refresh starts");
        let Some(iced_runtime::Action::Output(Message::LabelsReady(key, result))) =
            labels.next().await
        else {
            panic!("The label task must return its completion");
        };
        app.labels_ready(key, result);
    }

    fn create(host: &HeadlessHost, doc: &Document) -> DocHandle {
        host.store()
            .create(
                &Req::detached(Principal::local(), Access::Edit),
                doc.clone(),
            )
            .unwrap()
            .handle
    }

    async fn edit(
        host: &HeadlessHost,
        document: &DocHandle,
        action: &str,
        source: Option<&DocHandle>,
        ids: &[u64],
    ) {
        let receipt = call(
            host,
            "apply",
            json!({
                "document": document,
                "edit": action,
                "source": source,
                "ids": ids.iter().map(u64::to_string).collect::<Vec<_>>(),
                "base_revision": "0",
                "idempotency_key": null,
            }),
        )
        .await;
        assert_eq!(receipt["value"]["recorded"], true);
        assert_eq!(receipt["value"]["revision"], "1");
    }

    async fn assert_history(
        host: &HeadlessHost,
        document: &DocHandle,
        app: &App,
        before: &Document,
    ) {
        let undo = host
            .store()
            .step_target(
                &Req::detached(Principal::local(), Access::Edit),
                document,
                false,
            )
            .unwrap();
        assert_eq!(app.tab.history.peek(false), Some(before));
        assert_eq!(undo.target.as_ref(), Some(before), "Agent's raw Undo frame");
        assert_eq!(app.tab.history.frames(), 1);
        assert_eq!(frames(host, document).await, 1);
    }

    fn name(doc: &mut Document, text: &str) -> u64 {
        let smiles = reshiki::naming::document_identity(doc).unwrap().smiles;
        let atoms: Vec<_> = doc.atoms.iter().map(|atom| atom.id).collect();
        reshiki::molecule_names::show(doc, &atoms, text.into(), smiles, Default::default(), false)
            .unwrap()
    }

    fn forward_arrow(doc: &mut Document, atom: u64) -> u64 {
        let mut arrow = Arrow::new(
            doc.next_id(),
            doc.atom(atom).unwrap().position,
            Point::new(200., -140.),
            Preset::Forward,
            ArrowStyle::preset(Preset::Forward),
        );
        arrow.start_anchor = Some(Anchor {
            target: Target::Atom { atom },
            offset: Point::default(),
            direction: Point::new(0.75, -0.66),
            gap: 0.,
        });
        let arrow_id = arrow.id;
        doc.arrows.push(arrow);
        arrow_id
    }

    /// Dimethyl ether loses a methyl, exposing a hydrogen on the oxygen
    /// where the arrow starts. Its linked name is orphaned by that deletion.
    fn arrow_and_caption() -> (Document, u64, u64, u64) {
        let mut doc = Document::default();
        let left = doc.add_atom("C", Point::new(-42., 0.));
        let oxygen = doc.add_atom("O", Point::default());
        let removed = doc.add_atom("C", Point::new(-21., 36.373));
        doc.add_bond(left, oxygen, 1, "plain");
        doc.add_bond(oxygen, removed, 1, "plain");
        let caption = name(&mut doc, "dimethyl ether");
        let arrow_id = forward_arrow(&mut doc, oxygen);
        reshiki::reactions::assign(
            &mut doc,
            arrow_id,
            &[left, oxygen, removed],
            reshiki::reactions::Role::Reactant,
        )
        .unwrap();
        Refresh::calculate(&doc, &Refresh::default())
            .unwrap()
            .apply(&mut doc);
        let _ = reshiki::transaction::reconcile(&mut doc, Document::default()).unwrap();
        (doc, oxygen, removed, caption)
    }

    async fn app_delete(app: &mut App, id: u64) {
        app.tab.selected = vec![id];
        app.delete_selection();
        finish_label_refresh(app).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ops_apply_delete_repairs_the_attached_arrow_and_removes_the_orphaned_caption() {
        let (before, oxygen, removed, caption) = arrow_and_caption();
        let (mut app, _) = App::new();
        app.tab.doc = before.clone();
        app_delete(&mut app, removed).await;
        assert_eq!(before.atom(oxygen).unwrap().label_h, 0);
        assert_eq!(app.tab.doc.atom(oxygen).unwrap().label_h, 1);
        assert!(app.tab.doc.arrows[0].start.distance(before.arrows[0].start) > 1.);
        assert!(
            app.tab
                .doc
                .annotations
                .iter()
                .all(|annotation| annotation.id != caption)
        );
        assert!(app.tab.doc.molecule_names.is_empty());

        let host = HeadlessHost::new("9.8.7", Budgets::default());
        let document = create(&host, &before);
        edit(&host, &document, "delete", None, &[removed]).await;
        let (applied, _) = stored(&host, &document);
        assert_eq!(applied.arrows, app.tab.doc.arrows);
        assert_eq!(applied, app.tab.doc);
        assert_history(&host, &document, &app, &before).await;
    }

    #[cfg(not(feature = "desktop-lite"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ops_apply_insert_places_a_linked_caption_using_the_new_label() {
        let mut before = Document::default();
        before.annotations.push(reshiki::document::Annotation {
            background: None,
            id: before.next_id(),
            position: Point::new(0., 30.),
            text: "Products".into(),
            format: Default::default(),
            angle: 0.,
        });
        let mut fragment = Document::default();
        fragment.add_atom("O", Point::default());
        name(&mut fragment, "water");
        let (unreconciled, _) = reshiki::assistant::candidate(&before, &fragment, &[]).unwrap();
        let app = app_apply(&before, &fragment, vec![]).await;
        assert_eq!(app.tab.doc.atoms[0].label_h, 2);
        assert_eq!(app.tab.doc.annotations[0], before.annotations[0]);
        assert_eq!(app.tab.doc.annotations[1].text, "water");
        assert_ne!(
            app.tab.doc.annotations[1].position,
            unreconciled.annotations[1].position
        );

        let host = HeadlessHost::new("9.8.7", Budgets::default());
        let document = create(&host, &before);
        let source = create(&host, &fragment);
        edit(&host, &document, "insert", Some(&source), &[]).await;
        let (applied, _) = stored(&host, &document);
        assert_eq!(applied.annotations, app.tab.doc.annotations);
        assert_eq!(applied, app.tab.doc);
        assert_history(&host, &document, &app, &before).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ops_apply_delete_repairs_a_charged_atom_arrow_and_preserves_a_linked_caption() {
        let mut before = Document::default();
        let nitrogen = before.add_atom("N", Point::default());
        let atom = before.atom_mut(nitrogen).unwrap();
        atom.charge = 1;
        atom.display.hydrogen_position = HydrogenPosition::Right;
        let removed = before.add_atom("C", Point::new(42., 0.));
        before.add_bond(nitrogen, removed, 1, "plain");
        for position in [
            Point::new(-42., 0.),
            Point::new(0., -42.),
            Point::new(0., 42.),
        ] {
            let methyl = before.add_atom("C", position);
            before.add_bond(nitrogen, methyl, 1, "plain");
        }
        // The caption belongs to the carbon in a separate molecule.
        let carbon = before.add_atom("C", Point::new(250., -140.));
        reshiki::molecule_names::show(
            &mut before,
            &[carbon],
            "methane".into(),
            "C".into(),
            Default::default(),
            false,
        )
        .unwrap();
        forward_arrow(&mut before, nitrogen);
        Refresh::calculate(&before, &Refresh::default())
            .unwrap()
            .apply(&mut before);
        let _ = reshiki::transaction::reconcile(&mut before, Document::default()).unwrap();

        let (mut app, _) = App::new();
        app.tab.doc = before.clone();
        app_delete(&mut app, removed).await;
        assert_eq!(before.atom(nitrogen).unwrap().label_h, 0);
        let ammonium = app.tab.doc.atom(nitrogen).unwrap();
        assert_eq!((ammonium.charge, ammonium.label_h), (1, 1));
        assert!(app.tab.doc.arrows[0].start.distance(before.arrows[0].start) > 1.);
        assert_eq!(app.tab.doc.annotations, before.annotations);
        assert_eq!(app.tab.doc.molecule_names, before.molecule_names);

        let host = HeadlessHost::new("9.8.7", Budgets::default());
        let document = create(&host, &before);
        edit(&host, &document, "delete", None, &[removed]).await;
        let (applied, _) = stored(&host, &document);
        assert_eq!(applied, app.tab.doc);
        assert_history(&host, &document, &app, &before).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ops_apply_set_charge_matches_the_gui_edit_and_moves_anchored_ink() {
        let mut before = Document::default();
        let nitrogen = before.add_atom("N", Point::default());
        before.atom_mut(nitrogen).unwrap().display.hydrogen_position = HydrogenPosition::Right;
        for position in [
            Point::new(-42., 0.),
            Point::new(0., -42.),
            Point::new(0., 42.),
        ] {
            let methyl = before.add_atom("C", position);
            before.add_bond(nitrogen, methyl, 1, "plain");
        }
        let caption = name(&mut before, "trimethylamine");
        forward_arrow(&mut before, nitrogen);
        Refresh::calculate(&before, &Refresh::default())
            .unwrap()
            .apply(&mut before);
        let _ = reshiki::transaction::reconcile(&mut before, Document::default()).unwrap();

        let (mut app, _) = App::new();
        app.tab.doc = before.clone();
        app.tab.selected = vec![nitrogen];
        app.change_charge(1);
        finish_label_refresh(&mut app).await;
        assert_eq!(app.tab.selected, vec![nitrogen]);
        let ammonium = app.tab.doc.atom(nitrogen).unwrap();
        assert_eq!((ammonium.charge, ammonium.label_h), (1, 1));
        assert!(app.tab.doc.arrows[0].start.distance(before.arrows[0].start) > 1.);

        let host = HeadlessHost::new("9.8.7", Budgets::default());
        let document = create(&host, &before);
        let receipt = call(
            &host,
            "apply",
            json!({
                "document": document,
                "edit": "set",
                "base_revision": "0",
                "set": {"kind": "atom", "id": nitrogen.to_string(), "charge": 1},
            }),
        )
        .await;
        assert_eq!(receipt["value"]["recorded"], true);
        assert_eq!(receipt["value"]["deleted"], json!([caption.to_string()]));
        let (applied, _) = stored(&host, &document);
        assert_eq!(applied, app.tab.doc);
        assert_history(&host, &document, &app, &before).await;
    }

    #[cfg(not(feature = "desktop-lite"))]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ops_apply_inserts_as_the_app_applies_a_draft_with_its_label_refresh() {
        let (doc, [member, _, _, caption], ring, _) = analysis_drawing();
        // Ethanol: its oxygen gets a computed hydrogen.
        let mut fragment = Document::default();
        let atoms = [
            fragment.add_atom("C", Point::default()),
            fragment.add_atom("C", Point::new(42., 0.)),
            fragment.add_atom("O", Point::new(63., 36.373)),
        ];
        fragment.add_bond(atoms[0], atoms[1], 1, "plain");
        fragment.add_bond(atoms[1], atoms[2], 1, "plain");
        // Both sides start from the drawings the ops import reads.
        let base_native = String::from_utf8(doc.file_json().unwrap()).unwrap();
        let fragment_native = String::from_utf8(fragment.file_json().unwrap()).unwrap();
        let base = Document::from_native_file(base_native.as_bytes()).unwrap();
        let fragment = Document::from_native_file(fragment_native.as_bytes()).unwrap();
        let host = HeadlessHost::new("9.8.7", Budgets::default());
        for ids in [vec![], vec![member], vec![caption], ring] {
            let app = app_apply(&base, &fragment, base.expand_abbreviation_selection(&ids)).await;
            let document = import(&host, &base_native).await;
            let source = import(&host, &fragment_native).await;
            edit(&host, &document, "insert", Some(&source), &ids).await;
            let (applied, _) = stored(&host, &document);
            assert_eq!(applied, app.tab.doc, "{ids:?}");
            assert!(
                applied
                    .atoms
                    .iter()
                    .any(|atom| atom.element == "O" && atom.label_h == 1)
            );
            assert_eq!(
                frames(&host, &document).await,
                app.tab.history.frames(),
                "{ids:?}"
            );
        }
    }
}
