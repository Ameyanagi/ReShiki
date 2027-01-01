use super::test_support::{ethanol, record};
use super::*;

#[test]
fn generated_record_keeps_its_requested_unknown_stereo_preference() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = test_support::ethanol();
    let atoms = app
        .tab
        .doc
        .atoms
        .iter()
        .map(|atom| atom.id)
        .collect::<Vec<_>>();
    app.appearance.write_unknown_stereo = false;
    let requested = naming::selected_identity(&app.tab.doc, &atoms).unwrap();
    let _ = app.generate_structure_name(atoms.clone());
    let ticket = app.tab.naming.pending.unwrap().ticket();
    let _ = app.naming_action(Action::WriteUnknownStereo(true));
    let _ = app.naming_action(Action::Generated(
        ticket,
        Box::new(Ok((requested.clone(), test_support::record("CCO")))),
    ));
    assert!(app.tab.naming.structure.is_some());
    assert_eq!(app.tab.naming.structure_identity.as_ref(), Some(&requested));
    let mut current = requested;
    current.write_unknown_stereo = app.appearance.write_unknown_stereo;
    assert!(app.named_identity(&atoms, &current).is_none());
}

#[tokio::test]
async fn original_ir_preview_does_not_parse_the_display_smiles() -> Result<(), String> {
    let mut source = record("CCO");
    source.prepared = Some(
        reshiki::chemistry::smiles::read("CCO")
            .map_err(|error| error.to_string())?
            .prepared,
    );
    // The source text is an editable representation, separate from the
    // prepared chemistry and the canonical identity checked after drawing.
    source.smiles = "This is not SMILES".into();
    let preview = prepare_preview(
        LocalEngine::in_process(),
        source.clone(),
        source.smiles.clone(),
        Default::default(),
    )
    .await
    .map_err(|error| error.to_string())?;
    assert_eq!(preview.identity, "CCO");
    assert_eq!(preview.smiles, "CCO");
    assert!(!preview.modified);
    Ok(())
}

#[tokio::test]
async fn axial_name_previews_reperceive_the_axis_from_wedges() -> Result<(), String> {
    let mut binol = Vec::new();
    for (name, descriptor) in [
        ("(1M)-[1,1′-binaphthalene]-2,2′-diol", "M"),
        ("(1P)-[1,1′-binaphthalene]-2,2′-diol", "P"),
        (
            "(1M)-6,6′-dinitro[1,1′-biphenyl]-2,2′-dicarboxylic acid",
            "M",
        ),
        (
            "(1P)-2′,5′-dimethoxy-6-nitro[1,1′-biphenyl]-2-carboxylic acid",
            "P",
        ),
        (
            "(1M)-2′,6-diamino-6′-methoxy[1,1′-biphenyl]-2-carboxylic acid",
            "M",
        ),
        (
            "(2P)-2-[2-(hydroxymethyl)naphthalen-1-yl]-3,5-dimethylphenol",
            "P",
        ),
        (
            "(1M)-2′-hydroxy[1,1′-binaphthalen]-2-yl (1S)-2,2-dimethylcyclopropane-1-carboxylate",
            "M",
        ),
    ] {
        let parsed = naming::resolve_name(name, naming::Cancel::default())
            .await
            .map_err(|error| format!("{name}: {error}"))?;
        assert!(parsed.prepared.is_some(), "{name}: missing native IR input");
        let preview = prepare_preview(
            LocalEngine::in_process(),
            parsed.clone(),
            parsed.smiles.clone(),
            Default::default(),
        )
        .await
        .map_err(|error| format!("{name}: {error}"))?;
        assert!(
            preview
                .document
                .bonds
                .iter()
                .any(|bond| matches!(bond.display.as_str(), "wedge" | "hash")),
            "{name}"
        );
        for bond in preview
            .document
            .bonds
            .iter()
            .filter(|bond| matches!(bond.cip_label.as_deref(), Some("M" | "P")))
        {
            assert!(bond.stereo.is_none());
        }
        let molecule = reshiki::chemistry::document::prepare(&preview.document)
            .map_err(|error| error.to_string())?;
        let labelled =
            reshiki::chemistry::stereo::cip::label::assign(&molecule.state, &Default::default())
                .map_err(|error| error.to_string())?
                .state;
        let axes: Vec<_> = labelled
            .properties
            .bond_codes
            .iter()
            .filter_map(Option::as_deref)
            .filter(|code| matches!(*code, "M" | "P"))
            .collect();
        assert_eq!(axes, [descriptor], "{name}");
        naming::verify_identity(
            &parsed.canonical_smiles,
            &naming::structure_smiles(&preview.document)?,
        )?;
        // The editable field never shows the private axis maps.
        assert!(!preview.smiles.contains(":9000"), "{}", preview.smiles);
        if name.contains("binaphthalene]-2") {
            let axis_atom = |expected| {
                preview
                    .locants
                    .iter()
                    .find_map(|(&id, locant)| (locant.replace('′', "'") == expected).then_some(id))
                    .ok_or_else(|| format!("{name}: missing parent locant {expected}"))
            };
            let (one, primed_one) = (axis_atom("1")?, axis_atom("1'")?);
            let axis = labelled
                .graph
                .bonds
                .iter()
                .position(|bond| {
                    let (a, b) = (molecule.ids[bond.a], molecule.ids[bond.b]);
                    (a == one && b == primed_one) || (a == primed_one && b == one)
                })
                .ok_or_else(|| format!("{name}: locants 1 and 1' are not bonded"))?;
            assert_eq!(
                labelled.properties.bond_codes[axis].as_deref(),
                Some(descriptor),
                "{name}: parent locants must identify the specified atropisomer axis"
            );
            // An unedited Update rebuilds from the identity and keeps the axis.
            let rebuilt = prepare_preview(
                LocalEngine::in_process(),
                parsed.clone(),
                preview.identity.clone(),
                Default::default(),
            )
            .await
            .map_err(|error| format!("{name}: {error}"))?;
            assert_eq!(rebuilt.identity, preview.identity);
            binol.push(preview.identity);
        }
    }
    assert!(naming::verify_identity(&binol[0], &binol[1]).is_err());
    Ok(())
}

#[tokio::test]
async fn binol_name_import_preserves_the_legacy_atropisomer_identity() -> Result<(), String> {
    use reshiki::{chemistry, molecule_names};

    let name = "(1M)-[1,1'-binaphthalene]-2,2'-diol";
    // Frozen from main's protocol-6 fixture before 4ab8fd7b: semantic
    // CXSMILES plus axis { atoms: [11, 0], refs: [12, 1], clockwise: false }.
    let mut legacy = chemistry::smiles::read("C=1(C(=CC=C2C=CC=CC12)O)C=1C(=CC=C2C=CC=CC12)O")
        .map_err(|error| error.to_string())?
        .prepared
        .state;
    let axis = legacy
        .graph
        .bonds
        .iter()
        .position(|bond| matches!((bond.a, bond.b), (11, 0) | (0, 11)))
        .ok_or("Missing frozen BINOL axis")?;
    let refs = if legacy.graph.bonds[axis].a == 11 {
        vec![12, 1]
    } else {
        vec![1, 12]
    };
    legacy.metadata.bonds[axis].stereo = 7;
    legacy.metadata.bonds[axis].stereo_atoms = refs;
    let labelled = chemistry::stereo::cip::label::assign(&legacy, &Default::default())
        .map_err(|error| error.to_string())?;
    assert_eq!(
        labelled.state.properties.bond_codes[axis].as_deref(),
        Some("M")
    );
    let expected =
        molecule_names::canonical_identity(&legacy).map_err(|error| format!("{error:?}"))?;
    legacy.metadata.bonds[axis].stereo = 6;
    let opposite =
        molecule_names::canonical_identity(&legacy).map_err(|error| format!("{error:?}"))?;
    assert_ne!(
        expected, opposite,
        "The expectation must distinguish M from P"
    );

    let Outcome::Names(records, Some(preview)) = resolve_preview(
        LocalEngine::in_process(),
        name.into(),
        naming::Cancel::default(),
        Default::default(),
    )
    .await
    .map_err(|error| error.to_string())?
    else {
        return Err("Missing BINOL name-import preview".into());
    };
    assert!(
        records[0].prepared.is_some(),
        "Import must use the native IR"
    );
    let (mut app, _) = App::new();
    app.tab.naming.set_preview(*preview);
    let _ = app.naming_action(Action::Insert);
    let imported = chemistry::document::prepare(&app.tab.doc).map_err(|error| error.to_string())?;
    // C2-symmetric relabelling can exchange the naphthyl halves and change
    // their drawing orientation/locants while retaining the same axial hand.
    assert_eq!(
        molecule_names::canonical_identity(&imported.state)
            .map_err(|error| format!("{error:?}"))?,
        expected,
    );
    Ok(())
}

#[tokio::test]
async fn inspector_copy_name_prepares_rich_text_with_copy_as_gates_and_status() {
    use iced::futures::StreamExt;
    use reshiki::clipboard::{CopyFormat, prepare_name};

    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = ethanol();
    app.tab.selected = app.tab.doc.all_ids();
    let name = "N1-ethyl-N2-methylethane-1,2-diamine";
    let mut generated = record("CCO");
    generated.systematic_name = Some(name.into());
    let ticket = Ticket {
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        serial: 1,
    };
    app.tab.naming.structure = Some((ticket, generated));
    let before = app.tab.doc.clone();
    let task = app.naming_action(Action::CopyName);
    assert_eq!(app.status, "Preparing Name for the clipboard…");
    assert!(app.copy_as_busy && app.tab.clipboard_busy);
    assert_eq!(app.naming_action(Action::CopyName).units(), 0);
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    let Some(iced_runtime::Action::Output(Message::CopyAsPrepared(key, result))) =
        stream.next().await
    else {
        panic!("Expected the prepared rich name");
    };
    let copy = result.unwrap();
    // The library tests verify every representation of this prepared rich name.
    assert_eq!(copy, prepare_name(name.into()));
    assert_eq!(key.format, CopyFormat::Name);
    app.copy_as_written(key.clone(), Ok(copy.notices));
    assert_eq!(app.status, "Selection copied as Name");
    assert!(!app.copy_as_busy && !app.tab.clipboard_busy && !app.error);
    app.tab.revision += 1;
    assert_eq!(
        app.copy_as_prepared(key, Ok(prepare_name(name.into())))
            .units(),
        0
    );
    assert!(app.status.contains("Clipboard unchanged"));
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[tokio::test]
async fn name_smiles_preview_uses_the_documents_depiction_options() -> Result<(), String> {
    let smiles = "CC[C@](C)(Br)Cl";
    let options = DrawingOptions {
        two_wedge_stereocentres: true,
        ..Default::default()
    };
    let preview = prepare_preview(
        LocalEngine::in_process(),
        record(smiles),
        smiles.into(),
        options,
    )
    .await
    .map_err(|error| error.to_string())?;
    assert_eq!(
        preview
            .document
            .bonds
            .iter()
            .filter(|bond| matches!(bond.display.as_str(), "wedge" | "hash"))
            .count(),
        2
    );
    naming::verify_identity(
        &preview.identity,
        &naming::document_identity(&preview.document)?.smiles,
    )?;
    Ok(())
}

#[tokio::test]
async fn generated_fusion_hydrogens_preserve_formula_inchi_and_naming_outcomes()
-> Result<(), String> {
    let engine = LocalEngine::in_process();
    for (smiles, expected_hydrogens, expected_formula) in [
        ("C1CC[C@H]2CCCC[C@@H]2C1", 2, "C10H18"),
        (
            "C[C@]12CC[C@H]3[C@@H]([C@@H]1CC[C@@H]2O)CCC4=CC(=O)CC[C@]34C",
            3,
            "C19H28O2",
        ),
    ] {
        let mut shown_request = Request::import_smiles(smiles);
        shown_request.drawing_options = Some(DrawingOptions::default());
        let shown = engine
            .request(shown_request)
            .await?
            .document
            .ok_or("Missing drawing with fusion hydrogens")?;
        let mut hidden_request = Request::import_smiles(smiles);
        hidden_request.drawing_options = Some(DrawingOptions {
            ring_fusion_hydrogens: false,
            ..Default::default()
        });
        let hidden = engine
            .request(hidden_request)
            .await?
            .document
            .ok_or("Missing drawing without fusion hydrogens")?;
        assert_eq!(
            shown
                .atoms
                .iter()
                .filter(|atom| atom.element == "H")
                .count(),
            expected_hydrogens,
            "{smiles}"
        );
        assert!(hidden.atoms.iter().all(|atom| atom.element != "H"));

        // Analyze the resulting drawings, rather than the pre-depiction
        // importer state, to catch H double-counting or changed drawn stereo.
        let shown_analysis = engine
            .request(Request::molecule("analyze", shown.clone()))
            .await?
            .analysis
            .ok_or("Missing analysis of explicit fusion hydrogens")?;
        let hidden_analysis = engine
            .request(Request::molecule("analyze", hidden.clone()))
            .await?
            .analysis
            .ok_or("Missing analysis without fusion hydrogens")?;
        assert_eq!(shown_analysis.formula, expected_formula, "{smiles}");
        assert_eq!(shown_analysis.formula, hidden_analysis.formula, "{smiles}");
        assert!(shown_analysis.inchi.starts_with("InChI=1S/"));
        assert_eq!(shown_analysis.inchi, hidden_analysis.inchi, "{smiles}");
        assert_eq!(
            shown_analysis.inchikey, hidden_analysis.inchikey,
            "{smiles}"
        );

        let shown_identity = naming::document_identity(&shown)?;
        let hidden_identity = naming::document_identity(&hidden)?;
        naming::verify_identity(smiles, &shown_identity.smiles)?;
        naming::verify_identity(&shown_identity.smiles, &hidden_identity.smiles)?;
        // Exercise the same naming worker in-process so this check never
        // launches the application executable or a GUI.
        let name = |identity: &naming::Identity| -> Result<serde_json::Value, String> {
            let request = naming::worker::Request::Generate {
                protocol: naming::worker::PROTOCOL,
                profile: naming::openclatura::PROFILE.into(),
                smiles: identity.smiles.clone(),
                isotope_style: naming::IsotopeStyle::Iupac,
            };
            let response =
                naming::worker::respond(&serde_json::to_vec(&request).map_err(|e| e.to_string())?)?;
            let response: serde_json::Value =
                serde_json::from_slice(&response).map_err(|e| e.to_string())?;
            Ok(response["result"].clone())
        };
        let shown_name = name(&shown_identity)?;
        let hidden_name = name(&hidden_identity)?;
        assert_eq!(shown_name, hidden_name, "{smiles}");
    }
    Ok(())
}

#[test]
fn structure_naming_failures_do_not_create_name_import_notices() {
    for generate in [false, true] {
        for stale in [false, true] {
            let (mut app, _) = App::new();
            app.tab.busy = false;
            app.tab.doc = ethanol();
            app.tab.selected = app.tab.doc.all_ids();
            let action = if generate {
                Action::Generate
            } else {
                Action::ShowMoleculeName(app.tab.selected.clone())
            };
            let _ = app.naming_action(action);
            let pending = app.tab.naming.pending.unwrap();
            if generate {
                assert!(matches!(pending, Pending::Generate(_)));
            } else {
                assert!(matches!(pending, Pending::Caption(_)));
            }
            let detail = "openclatura: isotopic naming not ported";
            let result = if stale {
                app.tab.revision += 1;
                Ok(Outcome::Structure(record("CCO")))
            } else {
                Err(naming::Error::Rejected(detail.into()))
            };
            let before = app.tab.doc.clone();
            let _ = app.naming_action(Action::Finished(pending.ticket(), Box::new(result)));
            assert!(app.tab.naming.notice.is_none());
            assert_eq!(app.tab.doc, before);
            assert!(!app.tab.history.can_undo());
            if generate {
                assert_eq!(
                    app.tab.naming.structure_error.as_deref(),
                    Some(if stale {
                        "The drawing changed. Try again."
                    } else {
                        detail
                    })
                );
            } else {
                assert!(app.tab.naming.structure_error.is_none());
                assert!(app.error);
                assert_eq!(
                    app.status,
                    if stale {
                        "The molecule changed while naming. Show its name again"
                    } else {
                        detail
                    }
                );
            }
        }
    }
}

#[test]
fn structure_naming_preserves_import_notice_and_resolve_clears_only_that_notice() {
    for generate in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = ethanol();
        app.tab.selected = app.tab.doc.all_ids();
        app.tab.naming.name = "ethanol".into();
        let notice = "Keep the name import details";
        app.tab.naming.notice = Some(Notice::new(NoticeKind::Info, notice));
        let previous_error = "Previous structure naming error";
        app.tab.naming.structure_error = Some(previous_error.into());
        let action = if generate {
            Action::Generate
        } else {
            Action::ShowMoleculeName(app.tab.selected.clone())
        };
        let _ = app.naming_action(action);
        assert_eq!(app.tab.naming.notice.as_ref().unwrap().detail, notice);
        assert_eq!(
            app.tab.naming.structure_error.as_deref(),
            (!generate).then_some(previous_error)
        );
        let ticket = app.tab.naming.pending.unwrap().ticket();
        let detail = "Cannot generate this structure name";
        let _ = app.naming_action(Action::Finished(
            ticket,
            Box::new(Err(naming::Error::Rejected(detail.into()))),
        ));
        assert_eq!(app.tab.naming.notice.as_ref().unwrap().detail, notice);
        let structure_error = if generate { detail } else { previous_error };
        assert_eq!(
            app.tab.naming.structure_error.as_deref(),
            Some(structure_error)
        );
        let _ = app.naming_action(Action::Resolve);
        assert!(matches!(app.tab.naming.pending, Some(Pending::Request(_))));
        assert!(app.tab.naming.notice.is_none());
        assert_eq!(
            app.tab.naming.structure_error.as_deref(),
            Some(structure_error)
        );
    }
}

#[test]
fn cancelling_structure_naming_preserves_name_import_notice() {
    for generate in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = ethanol();
        app.tab.selected = app.tab.doc.all_ids();
        let notice = "Keep the name import details";
        app.tab.naming.notice = Some(Notice::new(NoticeKind::Info, notice));
        let action = if generate {
            Action::Generate
        } else {
            Action::ShowMoleculeName(app.tab.selected.clone())
        };
        let _ = app.naming_action(action);
        let _ = app.naming_action(Action::Cancel);
        assert!(!app.tab.naming.is_pending());
        assert!(app.tab.naming.local_cancel.is_none());
        assert_eq!(app.tab.naming.notice.as_ref().unwrap().detail, notice);
        let detail = "Local name generation was canceled";
        if generate {
            assert_eq!(app.tab.naming.structure_error.as_deref(), Some(detail));
        } else {
            assert!(app.tab.naming.structure_error.is_none());
            assert!(app.error);
            assert_eq!(app.status, detail);
        }
    }
}

#[test]
fn native_open_preserves_pending_naming_in_an_empty_source_tab() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let source = app.tab.id;
    let epoch = app.tab.file_epoch;
    assert!(app.update(Message::Naming(Action::Generate)).units() > 0);
    let ticket = app.tab.naming.pending.unwrap().ticket();
    assert!(!app.tab.reusable());
    let mut document = Document::default();
    document.add_atom("O", Point::default());
    let _ = app.update(Message::FilePrepared(Some((
        "pending-name-open.rsk".into(),
        Ok(super::super::files::Prepared::Native(
            Box::new(document.clone()),
            None,
        )),
    ))));
    assert_ne!(app.tab.id, source);
    assert!(app.tab.file_epoch > epoch);
    assert!(!app.tab.naming.is_pending());
    assert_eq!(app.tab.doc, document);
    let original = app.strip().find(|tab| tab.id == source).unwrap();
    assert_eq!(original.file_epoch, epoch);
    assert_eq!(original.naming.pending.unwrap().ticket(), ticket);
    let front = app.tab.id;
    let _ = app.update(Message::Tab(
        source,
        Box::new(Message::Naming(Action::Finished(
            ticket,
            Box::new(Ok(Outcome::Structure(record("CCO")))),
        ))),
    ));
    let original = app.strip().find(|tab| tab.id == source).unwrap();
    assert!(!original.naming.is_pending());
    assert_eq!(original.naming.structure.as_ref().unwrap().0, ticket);
    assert_eq!(app.tab.id, front);
    assert_eq!(app.tab.doc, document);
}

#[test]
fn file_epoch_clears_naming_and_old_completion_cannot_clear_a_new_request() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    assert!(app.update(Message::Naming(Action::Generate)).units() > 0);
    let old = app.tab.naming.pending.unwrap().ticket();
    assert!(app.tab.naming.local_cancel.is_some());
    // Retained generated names stay visible as previous names after a file change.
    app.tab.naming.structure = Some((old, record("CCO")));
    app.tab.naming.import_alias = Some(0);
    let epoch = app.tab.file_epoch;
    app.begin_file_epoch();
    assert!(app.tab.file_epoch > epoch);
    assert!(!app.tab.naming.is_pending());
    assert!(app.tab.naming.local_cancel.is_none());
    assert!(app.tab.naming.import_alias.is_none());
    assert_eq!(app.tab.naming.structure.as_ref().unwrap().0, old);
    assert!(app.update(Message::Naming(Action::Generate)).units() > 0);
    let current = app.tab.naming.pending.unwrap().ticket();
    assert_ne!(current, old);
    let _ = app.update(Message::Naming(Action::Finished(
        old,
        Box::new(Ok(Outcome::Structure(record("CCO")))),
    )));
    assert_eq!(app.tab.naming.pending.unwrap().ticket(), current);
    assert!(app.tab.naming.local_cancel.is_some());
    assert!(app.tab.naming.structure.is_none());
    assert!(app.tab.naming.notice.is_none());
    let _ = app.update(Message::Naming(Action::Finished(
        current,
        Box::new(Ok(Outcome::Structure(record("CCO")))),
    )));
    assert!(!app.tab.naming.is_pending());
    assert_eq!(app.tab.naming.structure.as_ref().unwrap().0, current);
}

#[tokio::test]
async fn preview_insertion_is_native_editable_and_one_history_step() -> Result<(), String> {
    let (mut app, _) = App::new();
    let preview = prepare_preview(
        app.engine.clone(),
        record("CCO"),
        "CCO".into(),
        Default::default(),
    )
    .await
    .map_err(|error| error.to_string())?;
    app.tab.naming.set_preview(preview);
    let preview = app.tab.naming.preview.as_ref().unwrap();
    let atom = preview.document.atoms[0].id;
    let point = preview.document.atoms[0].position;
    let _ = app.naming_action(Action::PreviewEdit(Edit::Move(vec![atom], 3., 0.)));
    assert_eq!(
        app.tab
            .naming
            .preview
            .as_ref()
            .unwrap()
            .document
            .atom(atom)
            .unwrap()
            .position,
        point.offset(3., 0.)
    );
    let original = app.tab.doc.clone();
    let _ = app.naming_action(Action::Insert);
    assert_eq!(app.tab.doc.atoms.len(), 3);
    assert_eq!(app.tab.doc.bonds.len(), 2);
    assert_eq!(naming::document_identity(&app.tab.doc)?.smiles, "CCO");
    let inserted = app.tab.doc.clone();
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, inserted);
    let json = serde_json::to_string(&app.tab.doc).map_err(|e| e.to_string())?;
    let restored: Document = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    assert_eq!(naming::document_identity(&restored)?.smiles, "CCO");
    Ok(())
}

#[tokio::test]
async fn exhausted_ids_report_failed_name_preview_without_changing_the_drawing()
-> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let preview = prepare_preview(
        app.engine.clone(),
        record("CCO"),
        "CCO".into(),
        Default::default(),
    )
    .await
    .map_err(|error| error.to_string())?;
    app.tab.doc.add_atom("O", Point::new(120., 80.));
    app.tab.doc.atoms[0].id = u64::MAX - 1;
    app.tab.doc.validate()?;
    let before = app.tab.doc.clone();
    let mut attempted = before.clone();
    assert!(editing::append(&mut attempted, &preview.document, Point::default()).is_empty());
    assert_eq!(attempted, before);
    app.tab.selected = before.all_ids();
    app.tool = Tool::Text;
    app.tab.camera.center = Point::new(320., -80.);
    app.tab.camera.zoom = 2.;
    let selected = app.tab.selected.clone();
    let camera = app.tab.camera;
    let revision = app.tab.revision;
    let history = (
        app.tab.history.can_undo(),
        app.tab.history.can_redo(),
        app.tab.history.frames(),
    );
    app.tab.naming.set_preview(preview);
    let notice = "Keep the preview details";
    app.tab.naming.notice = Some(Notice::new(NoticeKind::Info, notice));

    let _ = app.naming_action(Action::Insert);

    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.selected, selected);
    assert_eq!(app.tab.revision, revision);
    assert_eq!(
        (
            app.tab.history.can_undo(),
            app.tab.history.can_redo(),
            app.tab.history.frames(),
        ),
        history
    );
    assert!(app.error);
    assert_eq!(app.status, "Could not insert ethan-1-ol");
    assert_eq!(
        app.tab
            .naming
            .notice
            .as_ref()
            .map(|notice| notice.detail.as_str()),
        Some(notice)
    );
    assert_eq!(app.tool, Tool::Text);
    assert_eq!(app.tab.camera.center, camera.center);
    assert_eq!(app.tab.camera.zoom, camera.zoom);
    Ok(())
}

#[tokio::test]
async fn name_preview_is_placed_beside_a_caption_only_drawing() -> Result<(), String> {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc.annotations.push(reshiki::document::Annotation {
        background: None,
        angle: 0.,
        id: 1,
        position: Point::new(250., 80.),
        text: "Existing caption".into(),
        format: Default::default(),
    });
    app.tab.camera.center = Point::new(-100., -60.);
    let before = app.tab.doc.clone();
    let preview = prepare_preview(
        app.engine.clone(),
        record("CCO"),
        "CCO".into(),
        Default::default(),
    )
    .await
    .map_err(|error| error.to_string())?;
    let source = preview.document.clone();
    let center = editing::center(&source, &source.all_ids());
    let (_, existing_max) = before.bounds();
    let (insert_min, _) = source.bounds();
    let offset = Point::new(
        existing_max.x + before.drawing_style.bond_length_world - insert_min.x,
        app.tab.camera.center.y - center.y,
    );
    app.tab.naming.set_preview(preview);

    let _ = app.naming_action(Action::Insert);

    assert_eq!(app.tab.doc.annotations, before.annotations);
    assert_eq!(app.tab.doc.atoms.len(), source.atoms.len());
    for (inserted, original) in app.tab.doc.atoms.iter().zip(&source.atoms) {
        assert_eq!(
            inserted.position,
            original.position.offset(offset.x, offset.y)
        );
    }
    assert_eq!(
        app.tab.selected,
        app.tab
            .doc
            .atoms
            .iter()
            .map(|atom| atom.id)
            .collect::<Vec<_>>()
    );
    assert_eq!(app.tab.history.undo_frames().count(), 1);
    assert_eq!(app.tab.history.frames(), 1);
    assert!(!app.error);
    let status = "Name result inserted";
    assert_eq!(app.status, status);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
    Ok(())
}

#[tokio::test]
async fn native_preview_and_exchange_retain_specified_and_unspecified_stereo() -> Result<(), String>
{
    let engine = LocalEngine::default();
    for smiles in [
        "C[C@@H](O)C(=O)O",
        "C[C@H](O)C(=O)O",
        "CC(O)C(=O)O",
        "C/C=C/C",
        "C/C=C\\C",
        "[13CH3]CO",
        "CC(=O)[O-]",
    ] {
        let preview = prepare_preview(
            engine.clone(),
            record(smiles),
            smiles.into(),
            Default::default(),
        )
        .await
        .map_err(|error| error.to_string())?;
        naming::verify_identity(
            smiles,
            &naming::document_identity(&preview.document)?.smiles,
        )?;
        let mut request = Request::molecule("export", preview.document);
        request.format = Some("mol".into());
        let mol = engine
            .request(request)
            .await?
            .output
            .ok_or("Missing MOL export")?;
        let restored = engine
            .request(Request::import("mol", &mol))
            .await?
            .document
            .ok_or("Missing restored drawing")?;
        naming::verify_identity(smiles, &naming::document_identity(&restored)?.smiles)?;
    }
    Ok(())
}

#[tokio::test]
async fn warnings_and_unapplied_smiles_edits_block_insertion() -> Result<(), String> {
    let (mut app, _) = App::new();
    let mut source = record("CCO");
    source.warnings.push("Review native import layout".into());
    let preview = prepare_preview(app.engine.clone(), source, "CCO".into(), Default::default())
        .await
        .map_err(|error| error.to_string())?;
    app.tab.naming.set_preview(preview);
    let _ = app.naming_action(Action::Insert);
    assert!(app.tab.doc.atoms.is_empty());
    let _ = app.naming_action(Action::Acknowledge(true));
    let _ = app.naming_action(Action::Smiles("CCN".into()));
    let _ = app.naming_action(Action::Insert);
    assert!(app.tab.doc.atoms.is_empty());
    let _ = app.naming_action(Action::Smiles("CCO".into()));
    let _ = app.naming_action(Action::Insert);
    assert_eq!(app.tab.doc.atoms.len(), 3);
    Ok(())
}

#[tokio::test]
async fn changed_preview_no_longer_claims_original_chemical_name() -> Result<(), String> {
    let engine = LocalEngine::in_process();
    let mut source = record("CCO");
    source.prepared = Some(
        reshiki::chemistry::smiles::read("CCO")
            .map_err(|error| error.to_string())?
            .prepared,
    );
    let original = prepare_preview(
        engine.clone(),
        source.clone(),
        "CCO".into(),
        Default::default(),
    )
    .await
    .map_err(|error| error.to_string())?;
    assert!(!original.modified);
    let edited = prepare_preview(engine, source, "CCN".into(), Default::default())
        .await
        .map_err(|error| error.to_string())?;
    assert!(edited.modified);
    assert_eq!(edited.identity, "CCN");
    Ok(())
}

#[tokio::test]
async fn typing_during_preview_rebuild_retains_new_text_and_rejects_old_completion()
-> Result<(), String> {
    for action in [Action::UpdatePreview, Action::RestorePreview] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let initial = if matches!(action, Action::RestorePreview) {
            "CCN"
        } else {
            "CCO"
        };
        let preview = prepare_preview(
            app.engine.clone(),
            record("CCO"),
            initial.into(),
            Default::default(),
        )
        .await
        .map_err(|error| error.to_string())?;
        app.tab.naming.set_preview(preview);
        let _ = app.naming_action(Action::Smiles("CCN".into()));
        let result_identity = if matches!(action, Action::RestorePreview) {
            "CCO"
        } else {
            "CCN"
        };
        let _ = app.naming_action(action);
        let stale = app.tab.naming.pending.unwrap().ticket();
        let _ = app.naming_action(Action::Smiles("CCC".into()));
        assert!(app.tab.naming.pending.is_none());
        let old = prepare_preview(
            app.engine.clone(),
            record("CCO"),
            result_identity.into(),
            Default::default(),
        )
        .await
        .map_err(|error| error.to_string())?;
        let _ = app.naming_action(Action::Finished(
            stale,
            Box::new(Ok(Outcome::Preview(Box::new(old.clone())))),
        ));
        assert_eq!(app.tab.naming.smiles, "CCC");
        assert_eq!(app.tab.naming.preview.as_ref().unwrap().identity, initial);
        let _ = app.naming_action(Action::Insert);
        assert!(app.tab.doc.atoms.is_empty());
        assert!(!app.tab.history.can_undo());

        let _ = app.naming_action(Action::UpdatePreview);
        let latest = app.tab.naming.pending.unwrap().ticket();
        let _ = app.naming_action(Action::Finished(
            stale,
            Box::new(Ok(Outcome::Preview(Box::new(old)))),
        ));
        assert_eq!(app.tab.naming.pending.unwrap().ticket(), latest);
        assert_eq!(app.tab.naming.smiles, "CCC");
        let current = prepare_preview(
            app.engine.clone(),
            record("CCO"),
            "CCC".into(),
            Default::default(),
        )
        .await
        .map_err(|error| error.to_string())?;
        let _ = app.naming_action(Action::Finished(
            latest,
            Box::new(Ok(Outcome::Preview(Box::new(current)))),
        ));
        assert_eq!(app.tab.naming.preview.as_ref().unwrap().identity, "CCC");
        let _ = app.naming_action(Action::Insert);
        assert_eq!(naming::document_identity(&app.tab.doc)?.smiles, "CCC");
    }
    Ok(())
}

#[tokio::test]
async fn preview_text_edits_do_not_cancel_independent_local_name_generation() -> Result<(), String>
{
    let (mut app, _) = App::new();
    let preview = prepare_preview(
        app.engine.clone(),
        record("CCO"),
        "CCO".into(),
        Default::default(),
    )
    .await
    .map_err(|error| error.to_string())?;
    app.tab.doc = preview.document.clone();
    app.tab.selected = app.tab.doc.all_ids();
    app.tab.naming.set_preview(preview);
    let _ = app.naming_action(Action::Generate);
    let ticket = app.tab.naming.pending.unwrap().ticket();
    let _ = app.naming_action(Action::Smiles("CCC".into()));
    assert_eq!(app.tab.naming.pending.unwrap().ticket(), ticket);
    let _ = app.naming_action(Action::Finished(
        ticket,
        Box::new(Ok(Outcome::Structure(record("CCO")))),
    ));
    assert!(app.tab.naming.structure.is_some());
    assert_eq!(app.tab.naming.smiles, "CCC");
    assert_eq!(app.tab.naming.preview.as_ref().unwrap().identity, "CCO");
    Ok(())
}

#[test]
fn stale_results_cannot_reach_another_local_document_or_request() {
    let (mut app, _) = App::new();
    let ticket = app.naming_ticket();
    let _ = app.naming_action(Action::Name("aspirin".into()));
    let _ = app.naming_action(Action::Finished(
        ticket,
        Box::new(Ok(Outcome::Names(vec![record("CCO")], None))),
    ));
    assert!(app.tab.naming.candidates.is_empty());
    let ticket = app.naming_ticket();
    app.tab.revision += 1;
    let _ = app.naming_action(Action::Finished(
        ticket,
        Box::new(Ok(Outcome::Structure(record("CCO")))),
    ));
    assert!(app.tab.naming.structure.is_none());
}

#[tokio::test]
async fn caption_requires_current_graph_and_is_undoable() -> Result<(), String> {
    let (mut app, _) = App::new();
    let preview = prepare_preview(
        app.engine.clone(),
        record("CCO"),
        "CCO".into(),
        Default::default(),
    )
    .await
    .map_err(|error| error.to_string())?;
    app.tab.doc = preview.document;
    app.tab.selected = app.tab.doc.all_ids();
    let ticket = Ticket {
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        serial: 0,
    };
    app.tab.naming.structure = Some((ticket, record("CCO")));
    let _ = app.naming_action(Action::Caption);
    assert_eq!(app.tab.doc.annotations[0].text, "ethan-1-ol");
    let _ = app.update(Message::Undo);
    assert!(app.tab.doc.annotations.is_empty());
    app.tab.selected.clear();
    let _ = app.naming_action(Action::Caption);
    assert!(app.tab.doc.annotations.is_empty());
    Ok(())
}

#[tokio::test]
#[ignore = "Opt-in native renderer accessibility metadata and dispatch"]
async fn controls_publish_named_native_actions_and_editable_values() -> Result<(), String> {
    use iced::advanced::{
        renderer::Headless,
        widget::{Id, Operation},
    };
    use reshiki::accessibility::{Activate, Collect};

    #[derive(Default)]
    struct StatusTag {
        bounds: Option<iced::Rectangle>,
        preferred_label: bool,
        text: Vec<String>,
    }
    impl Operation for StatusTag {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn container(&mut self, id: Option<&Id>, bounds: iced::Rectangle) {
            if id == Some(&Id::from("naming.name-status")) {
                self.bounds = Some(bounds);
            }
        }
        fn text(&mut self, _: Option<&Id>, _: iced::Rectangle, text: &str) {
            self.preferred_label |= text == "Preferred IUPAC name";
            self.text.push(text.into());
        }
    }

    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.naming.name = "ethanol".into();
    let mut source = record("CCO");
    source
        .warnings
        .push("Check this source interpretation".into());
    let preview = prepare_preview(
        app.engine.clone(),
        source.clone(),
        "CCO".into(),
        Default::default(),
    )
    .await
    .map_err(|error| error.to_string())?;
    app.tab.naming.set_preview(preview);
    let credit = "Generated by openclatura 0.4.3 Rust port and exactly reconstructed by the OPSIN Rust port.";
    source.warnings.push(credit.into());
    source.synonyms = naming::aliases_for_smiles(&source.canonical_smiles)?;
    let alias_source = source
        .synonyms
        .first()
        .ok_or("Ethanol alias missing")?
        .source
        .label();
    app.tab.naming.structure = Some((
        Ticket {
            epoch: app.tab.file_epoch,
            revision: app.tab.revision,
            serial: 0,
        },
        source,
    ));
    let size = iced::Size::new(340., 2400.);
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .ok_or("No renderer")?;
    let mut ui = iced_runtime::UserInterface::build(
        app.naming_panel(),
        size,
        Default::default(),
        &mut renderer,
    );
    let mut name_status = StatusTag::default();
    ui.operate(&renderer, &mut name_status);
    let bounds = name_status.bounds.ok_or("Name status tag missing")?;
    assert!(
        bounds.width > 0. && bounds.y + bounds.height <= size.height,
        "{bounds:?}"
    );
    assert!(name_status.preferred_label);
    assert!(
        name_status
            .text
            .iter()
            .any(|text| text == "Checked by parsing it back")
    );
    assert!(
        name_status
            .text
            .iter()
            .any(|text| text == "Check this source interpretation")
    );
    assert!(
        !name_status
            .text
            .iter()
            .any(|text| text == credit || text == &alias_source)
    );
    let mut collect = Collect::new(iced::Rectangle::with_size(size));
    ui.operate(
        &renderer,
        &mut iced::advanced::widget::operation::black_box(&mut collect),
    );
    let snapshot = collect.snapshot();
    assert!(snapshot.duplicate_ids.is_empty());
    for id in [
        "naming.name",
        "naming.smiles",
        "naming.resolve",
        "naming.generate",
        "naming.acknowledge",
        "naming.insert",
        "naming.copy-name",
        "naming.caption",
    ] {
        let node = snapshot
            .nodes
            .iter()
            .find(|node| node.id == id)
            .unwrap_or_else(|| panic!("Missing {id}"));
        assert!(!node.name.is_empty());
        assert!(node.visible_bounds.is_some(), "Invisible {id}");
    }
    for (id, value) in [
        ("naming.copy-name", credit),
        ("naming-alias-copy-0", &alias_source),
    ] {
        let control = snapshot.nodes.iter().find(|node| node.id == id).unwrap();
        assert_eq!(control.value.as_deref(), Some(value));
    }
    let input = snapshot
        .nodes
        .iter()
        .find(|node| node.id == "naming.name")
        .unwrap();
    assert_eq!(input.value.as_deref(), Some("ethanol"));
    let mut activate = Activate::<Message>::new("naming.resolve");
    ui.operate(
        &renderer,
        &mut iced::advanced::widget::operation::black_box(&mut activate),
    );
    assert!(matches!(
        activate.message(),
        Some(Message::Naming(Action::Resolve))
    ));
    Ok(())
}

#[tokio::test]
async fn radical_cation_name_shows_the_neutral_parent_check() -> Result<(), String> {
    use crate::app::drawing_polish_qa::Ui;
    use crate::appearance::Mode;
    use iced::advanced::widget::{Id, Operation};
    use reshiki::canvas_theme::CanvasTheme;

    #[derive(Default)]
    struct CheckText(Option<(String, iced::Rectangle)>);
    impl Operation for CheckText {
        fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
            operate(self);
        }
        fn text(&mut self, _: Option<&Id>, bounds: iced::Rectangle, text: &str) {
            if text.starts_with("Checked ") {
                self.0 = Some((text.into(), bounds));
            }
        }
    }

    let smiles = "[CH+]1[CH]C=CC=C1";
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.recovered.clear();
    app.tab.doc = prepare_preview(
        LocalEngine::in_process(),
        record(smiles),
        smiles.into(),
        Default::default(),
    )
    .await
    .map_err(|error| error.to_string())?
    .document;
    reshiki::atom_labels::refresh::refresh_hydrogens(&Document::default(), &mut app.tab.doc);
    app.tab.selected = app.tab.doc.atoms.iter().map(|atom| atom.id).collect();
    let identity = naming::selected_identity(&app.tab.doc, &app.tab.selected)?;
    let generated = naming::generate_name(&identity, naming::Cancel::default())
        .await
        .map_err(|error| error.to_string())?;
    assert_eq!(
        generated.systematic_name.as_deref(),
        Some("benzene radical cation")
    );
    test_support::generated(&mut app, generated);
    app.inspector_open = true;
    app.inspector_tab = InspectorTab::Names;

    if let Some(directory) = std::env::var_os("RESHIKI_NEUTRAL_PARENT_QA") {
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        for size in [iced::Size::new(1280., 820.), iced::Size::new(1024., 700.)] {
            let _ = app.update(Message::WindowSize(size));
            app.set_viewport(iced::Size::new(
                size.width - 104. - app.inspector_width(),
                size.height - 180.,
            ));
            let _ = app.update(Message::Fit);
            for (theme, mode, paper) in [
                ("light", Mode::Light, CanvasTheme::Light),
                ("dark", Mode::Dark, CanvasTheme::Dark),
            ] {
                app.appearance.mode = mode;
                app.tab.doc.canvas_theme = paper;
                let mut ui = Ui::new(size, false).await;
                ui.capture(
                    &app,
                    Some(&directory.join(format!("neutral-parent-{theme}-{}.png", size.width))),
                );
            }
        }
    }

    let size = iced::Size::new(1024., 700.);
    let mut ui = Ui::new(size, false).await;
    let mut check = CheckText::default();
    ui.operate(&app, &mut check);
    let (label, bounds) = check.0.ok_or("Name check label missing")?;
    assert_eq!(label, "Checked on the neutral parent");
    assert!(bounds.width > 0. && bounds.x >= 0. && bounds.x + bounds.width <= size.width);
    assert!(bounds.height > 0. && bounds.y >= 0. && bounds.y + bounds.height <= size.height);
    Ok(())
}

#[tokio::test]
#[ignore = "Opt-in real renderer scrolled preview pointer regression"]
async fn scrolled_insert_click_reaches_button_instead_of_preview() -> Result<(), String> {
    use iced::advanced::renderer::Headless;
    use iced::advanced::widget::operation::{self, scrollable::AbsoluteOffset};
    use iced::{Event, mouse};
    use reshiki::accessibility::Collect;
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let preview = prepare_preview(
        app.engine.clone(),
        record("CCO"),
        "CCO".into(),
        Default::default(),
    )
    .await
    .map_err(|error| error.to_string())?;
    app.tab.naming.set_preview(preview);
    let size = iced::Size::new(340., 620.);
    let mut renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name(reshiki::style::ui_font_family()),
        iced::Pixels(16.),
        None,
    )
    .await
    .ok_or("No renderer")?;
    let mut ui = iced_runtime::UserInterface::build(
        iced::widget::scrollable(app.naming_panel())
            .id("naming-test-scroll")
            .height(620),
        size,
        Default::default(),
        &mut renderer,
    );
    let mut scroll = operation::scrollable::scroll_to::<()>(
        iced::advanced::widget::Id::from("naming-test-scroll"),
        AbsoluteOffset {
            x: Some(0.),
            y: Some(300.),
        },
    );
    ui.operate(&renderer, &mut operation::black_box(&mut scroll));
    let mut collect = Collect::new(iced::Rectangle::with_size(size));
    ui.operate(&renderer, &mut operation::black_box(&mut collect));
    let bounds = collect
        .snapshot()
        .nodes
        .iter()
        .find(|n| n.id == "naming.insert")
        .and_then(|n| n.visible_bounds)
        .ok_or("Insert control not visible after scroll")?;
    let point = bounds.center();
    let mut messages = vec![];
    for event in [
        Event::Mouse(mouse::Event::CursorMoved { position: point }),
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ] {
        ui.update(
            &[event],
            mouse::Cursor::Available(point),
            &mut renderer,
            &mut iced::advanced::clipboard::Null,
            &mut messages,
        );
    }
    assert!(
        messages
            .iter()
            .any(|m| matches!(m, Message::Naming(Action::Insert))),
        "Scrolled click produced {messages:?}"
    );
    assert!(
        !messages
            .iter()
            .any(|m| matches!(m, Message::Naming(Action::PreviewEdit(Edit::Select(_)))))
    );
    drop(ui);
    for message in messages {
        let _ = app.update(message);
    }
    assert_eq!(app.tab.doc.atoms.len(), 3);
    assert!(app.tab.history.can_undo());
    Ok(())
}

#[test]
fn local_parse_cancels_obsolete_tickets() {
    let (mut app, _) = App::new();
    let _ = app.naming_action(Action::Name("ethanol".into()));
    let _ = app.naming_action(Action::Resolve);
    assert!(app.tab.naming.pending.is_some());
    assert!(app.tab.naming.local_cancel.is_some());
    let ticket = app.tab.naming.pending.unwrap().ticket();
    let _ = app.naming_action(Action::Cancel);
    assert!(app.tab.naming.pending.is_none());
    assert!(app.tab.naming.local_cancel.is_none());
    let notice = app.tab.naming.notice.as_ref().unwrap();
    assert_eq!(notice.kind, NoticeKind::Retry);
    assert_eq!(notice.detail, "Local name parsing was canceled");
    assert_eq!(notice.summary(), notice.detail);
    let _ = app.naming_action(Action::Finished(
        ticket,
        Box::new(Ok(Outcome::Names(vec![record("CCO")], None))),
    ));
    assert!(app.tab.naming.candidates.is_empty());
    assert_eq!(app.tab.naming.name, "ethanol");
    let _ = app.naming_action(Action::Resolve);
    assert!(app.tab.naming.local_cancel.is_some());
    let _ = app.naming_action(Action::Name("propane".into()));
    assert!(app.tab.naming.pending.is_none());
    assert!(app.tab.naming.local_cancel.is_none());
    assert_eq!(app.tab.naming.name, "propane");
}

#[test]
fn changing_peptide_mode_cancels_requests_and_invalidates_the_interpretation() {
    for dock in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let _ = app.naming_action(Action::Name("AG".into()));
        let _ = app.naming_action(Action::PeptideSequence(true));
        if dock {
            let _ = app.insert_name_import(crate::app::engine_jobs::InsertPlacement::BesideDrawing);
        } else {
            let _ = app.naming_action(Action::Resolve);
        }
        let ticket = app.tab.naming.pending.unwrap().ticket();
        app.tab.naming.candidates = vec![record("CCO")];
        app.tab.naming.set_preview(Preview::new(
            record("CCO"),
            ethanol(),
            vec!["Review this interpretation".into()],
            "CCO".into(),
        ));
        app.tab.naming.acknowledged = true;
        app.tab.naming.import_alias = Some(0);
        app.tab.naming.notice = Some(Notice::new(NoticeKind::Info, "Previous interpretation"));
        let before = app.tab.doc.clone();

        let _ = app.naming_action(Action::PeptideSequence(false));
        let _ = app.naming_action(Action::Finished(
            ticket,
            Box::new(Ok(Outcome::Names(vec![record("CCO")], None))),
        ));

        assert_eq!(app.tab.naming.name, "AG");
        assert!(!app.tab.naming.peptide_sequence);
        assert!(app.tab.naming.pending.is_none());
        assert!(app.tab.naming.local_cancel.is_none());
        assert!(app.tab.naming.preview.is_none());
        assert!(app.tab.naming.candidates.is_empty());
        assert!(app.tab.naming.notice.is_none());
        assert!(app.tab.naming.import_alias.is_none());
        assert!(!app.tab.naming.acknowledged);
        assert_eq!(app.tab.doc, before);
        assert!(!app.tab.history.can_undo());
    }
}

#[tokio::test]
async fn symbol_previews_keep_the_read_as_interpretation_and_default_warnings() -> Result<(), String>
{
    for (name, expanded_fragment) in [
        ("Boc-Ala-Gly-OMe", "L-alanyl-glycine methyl ester"),
        ("Gal(b1-4)GlcNAc", "galactopyranosyl"),
    ] {
        let outcome = resolve_preview(
            LocalEngine::in_process(),
            name.into(),
            naming::Cancel::default(),
            DrawingOptions::default(),
        )
        .await
        .map_err(|error| error.to_string())?;
        let Outcome::Names(records, Some(preview)) = outcome else {
            return Err("Missing symbol preview".into());
        };
        assert_eq!(records[0].title, name);
        assert_eq!(preview.record.title, name);
        assert!(
            preview
                .record
                .interpreted_name()
                .is_some_and(|expanded| expanded.contains(expanded_fragment)),
            "{name}: {:?}",
            preview.record.interpreted_name()
        );
        assert!(preview.record.systematic_name.is_none());
        assert!(preview.needs_acknowledgement());
        naming::verify_identity(
            &preview.record.canonical_smiles,
            &naming::document_identity(&preview.document)?.smiles,
        )?;
    }
    Ok(())
}

#[tokio::test]
async fn wave_one_opening_names_starts_naming_a_selection() {
    use crate::app::drawing_polish_qa::Ui;
    let (mut app, _) = App::new();
    let atom = app.tab.doc.add_atom("O", Point::default());
    app.tab.selected = vec![atom];
    let _ = app.update(Message::Inspector(InspectorTab::Names));
    assert!(!app.naming_idle());
    let mut ui = Ui::new(iced::Size::new(1024., 700.), false).await;
    ui.activate(&mut app, "inspector-tab-Properties");
    assert_eq!(app.inspector_tab, InspectorTab::Properties);
    assert!(app.inspector_open);
}
