use super::*;
use crate::app::Job;
use reshiki::document::Document;

fn copy_key(app: &App) -> CopyAsKey {
    CopyAsKey {
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        selected: app.tab.selected.clone(),
        format: CopyFormat::Smiles,
        model: None,
        what: None,
    }
}

fn drawing_points(document: &Document) -> Vec<Point> {
    let mut points: Vec<_> = document.atoms.iter().map(|atom| atom.position).collect();
    points.extend(document.annotations.iter().map(|caption| caption.position));
    for arrow in &document.arrows {
        points.extend([arrow.start, arrow.end]);
        points.extend(arrow.control);
        if let Some(controls) = arrow.cubic {
            points.extend(controls);
        }
        for node in &arrow.nodes {
            points.push(node.point);
            points.extend(node.controls);
        }
    }
    for graphic in &document.graphics {
        points.extend([
            graphic.origin,
            graphic.origin.offset(graphic.axis_x.x, graphic.axis_x.y),
            graphic.origin.offset(graphic.axis_y.x, graphic.axis_y.y),
        ]);
    }
    points
}

#[tokio::test]
async fn copy_model_file_prepares_selected_geometry_and_rejects_an_old_selection() {
    use reshiki::models3d::{ForceField, Model3d, Placed};
    let (mut app, _) = App::new();
    let id = app.tab.doc.add_atom("O", Point::default());
    app.tab.doc.models.push(Model3d::new(
        &app.tab.doc,
        vec![Placed { id, xyz: [0.; 3] }],
        vec![],
        ForceField::default(),
    ));
    app.tab.inspector_ui.stl_size = Some("85.5".into());
    for format in [CopyFormat::Glb, CopyFormat::Stl] {
        if !format.available() {
            continue;
        }
        app.tab.selected = vec![id];
        let (index, output) = app.model_copy_target(format).unwrap();
        if let reshiki::model_export::Format::Stl { longest_mm } = output {
            assert_eq!(longest_mm, 85.5);
        }
        let expected =
            reshiki::model_export::encode(&app.tab.doc, &app.tab.doc.models[index], output)
                .unwrap();
        let (key, copy) = prepared_text(app.copy_as(format)).await;
        assert_eq!(key.model, Some(index));
        assert_eq!(
            copy,
            reshiki::clipboard::prepare_model_file(format, expected).unwrap()
        );
        app.tab.selected.clear();
        assert_eq!(app.copy_as_prepared(key, Ok(copy)).units(), 0);
        assert!(!app.clipboard_working());
        assert!(app.status.contains("Clipboard unchanged"));
    }
}

pub(in crate::app) fn energy_profile_scheme() -> Document {
    energy_profile_scheme_with_group(None)
}

fn energy_profile_scheme_with_group(
    group: Option<reshiki::stereo_groups::StereoGroup>,
) -> Document {
    use reshiki::{
        arrows::{ArrowStyle, Preset},
        document::Arrow,
        graphics::{
            EnergyProfile, EnergyProfileState, EnergyProfileStateKind as Kind, EnergyProfileStep,
            Graphic,
        },
        reactions::{Participant, Reaction},
    };
    let mut doc = Document::default();
    let r = doc.add_atom("C", Point::new(-100., 0.));
    let p = doc.add_atom("C", Point::new(220., 0.));
    for atom in &mut doc.atoms {
        atom.map_num = 1;
        atom.stereo_group = group;
    }
    let arrow = doc.next_id();
    doc.arrows.push(Arrow::new(
        arrow,
        Point::default(),
        Point::new(120., 0.),
        Preset::Forward,
        ArrowStyle::default(),
    ));
    let mut reaction = Reaction::new(arrow);
    reaction.reactants.push(Participant {
        atoms: vec![r],
        coefficient: 1,
    });
    reaction.products.push(Participant {
        atoms: vec![p],
        coefficient: 1,
    });
    let key = crate::app::xtb::ts::profile::source_key(&doc, &reaction);
    doc.reactions.push(reaction);
    let profile = EnergyProfile::new(
        arrow,
        key,
        "GFN2-xTB".into(),
        [Kind::Reactant, Kind::Product]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| EnergyProfileState {
                kind,
                label: if i == 0 { "R" } else { "P" }.into(),
                energy_kcal: -(i as f64),
                geometry: None,
            })
            .collect(),
        vec![EnergyProfileStep {
            unresolved: false,
            from: 0,
            to: 1,
            transition: None,
            source: None,
            source_key: None,
            irc: vec![],
        }],
    );
    let id = doc.next_id();
    doc.graphics.push(Graphic::energy_profile(
        id,
        Point::new(0., 80.),
        Point::new(240., 140.),
        profile,
        Default::default(),
    ));
    doc.validate().unwrap();
    doc
}

fn native_clipboard_snapshot(app: &App) -> Vec<u8> {
    serde_json::to_vec(&app.native_copy_snapshot().current()).unwrap()
}

fn paste_native_snapshot(app: &mut App, bytes: &[u8], plain_text: bool) {
    if plain_text {
        let _ = app.pasted(Some(format!(
            "{}{}",
            editing::CLIPBOARD_PREFIX,
            std::str::from_utf8(bytes).unwrap()
        )));
    } else {
        app.clipboard_read(
            app.tab.file_epoch,
            app.tab.revision,
            PasteOutcome::from_native_json(bytes),
        );
    }
    assert!(!app.error, "{}", app.status);
}

#[test]
fn same_document_scheme_copy_and_cut_keep_remapped_profiles_current() {
    use reshiki::graphics::EnergyUnit;
    for cut in [false, true] {
        let (mut app, _) = App::new();
        app.tab.doc = energy_profile_scheme();
        app.tab.selected = app.tab.doc.all_ids();
        let old_arrow = app.tab.doc.arrows[0].id;
        let extra = app.tab.doc.add_atom("N", Point::new(600., 0.));
        let bytes = native_clipboard_snapshot(&app);
        if cut {
            app.clipboard_written(
                app.tab.file_epoch,
                app.tab.revision,
                app.tab.selected.clone(),
                success(),
            );
            assert!(app.tab.doc.arrows.is_empty());
        }
        app.clipboard_read(
            app.tab.file_epoch,
            app.tab.revision,
            PasteOutcome::from_native_json(&bytes),
        );
        assert!(!app.error, "{}", app.status);
        assert!(app.tab.doc.atom(extra).is_some());
        let arrow = app.tab.doc.arrows.last().unwrap().id;
        assert_ne!(arrow, old_arrow);
        let profile = app
            .tab
            .doc
            .graphics
            .last()
            .unwrap()
            .energy_profile
            .as_deref()
            .unwrap();
        assert!(profile.linked);
        assert_eq!(profile.source, Some(arrow));
        assert!(crate::app::xtb::ts::profile::source_current(
            &app.tab.doc,
            profile
        ));
        app.update_energy_profile_units(EnergyUnit::KjPerMol);
        assert_eq!(
            app.tab
                .doc
                .graphics
                .last()
                .unwrap()
                .energy_profile
                .as_deref()
                .unwrap()
                .unit,
            EnergyUnit::KjPerMol
        );
    }
}

#[test]
fn profile_only_paste_twice_stays_unlinked_in_same_and_other_documents() {
    for plain_text in [false, true] {
        for other_document in [false, true] {
            let (mut app, _) = App::new();
            app.tab.doc = energy_profile_scheme();
            app.tab.selected = vec![app.tab.doc.graphics[0].id];
            let original = app.tab.doc.graphics[0].energy_profile.clone();
            let mut snapshot = original.as_deref().unwrap().clone();
            snapshot.unlink();
            let bytes = native_clipboard_snapshot(&app);
            if other_document {
                app.add_tab();
                app.tab.doc = energy_profile_scheme();
            }
            for _ in 0..2 {
                paste_native_snapshot(&mut app, &bytes, plain_text);
            }
            assert_eq!(app.tab.doc.arrows.len(), 1);
            assert_eq!(app.tab.doc.graphics.len(), 3);
            assert_eq!(app.tab.doc.graphics[0].energy_profile, original);
            for graphic in &app.tab.doc.graphics[1..] {
                assert_eq!(graphic.energy_profile.as_deref(), Some(&snapshot));
            }
        }
    }
}

#[test]
fn scheme_paste_remaps_profiles_in_other_documents_and_after_file_replacement() {
    for plain_text in [false, true] {
        for replace in [false, true] {
            let (mut app, _) = App::new();
            app.tab.doc = energy_profile_scheme();
            app.tab.selected = app.tab.doc.all_ids();
            let bytes = native_clipboard_snapshot(&app);
            if replace {
                app.begin_file_epoch();
            } else {
                app.add_tab();
            }
            app.tab.doc = energy_profile_scheme();
            let old_arrow = app.tab.doc.arrows[0].id;
            paste_native_snapshot(&mut app, &bytes, plain_text);
            let arrow = app.tab.doc.arrows.last().unwrap().id;
            assert_ne!(arrow, old_arrow);
            let profile = app
                .tab
                .doc
                .graphics
                .last()
                .unwrap()
                .energy_profile
                .as_deref()
                .unwrap();
            assert!(profile.linked);
            assert_eq!(profile.source, Some(arrow));
            assert!(crate::app::xtb::ts::profile::source_current(
                &app.tab.doc,
                profile
            ));
        }
    }
}

#[test]
fn same_document_scheme_paste_keeps_profiles_current_after_stereo_group_renumbering() {
    use reshiki::stereo_groups::{Kind, StereoGroup};
    for kind in [Kind::And, Kind::Or] {
        let group = StereoGroup { kind, number: 1 };
        let (mut app, _) = App::new();
        app.tab.doc = energy_profile_scheme_with_group(Some(group));
        app.tab.selected = app.tab.doc.all_ids();
        let bytes = native_clipboard_snapshot(&app);
        paste_native_snapshot(&mut app, &bytes, false);
        assert_eq!(app.tab.doc.atoms[0].stereo_group, Some(group));
        let pasted_group = app.tab.doc.atoms[2].stereo_group.unwrap();
        assert_eq!(pasted_group.kind, kind);
        assert_ne!(pasted_group.number, group.number);
        assert_eq!(app.tab.doc.atoms[3].stereo_group, Some(pasted_group));
        let profile = app
            .tab
            .doc
            .graphics
            .last()
            .unwrap()
            .energy_profile
            .as_deref()
            .unwrap();
        assert!(profile.linked);
        assert_eq!(profile.source, Some(app.tab.doc.arrows[1].id));
        assert!(crate::app::xtb::ts::profile::source_current(
            &app.tab.doc,
            profile
        ));
    }
}

#[test]
fn profile_only_paste_cannot_bind_to_an_existing_replacement_arrow_with_the_same_id() {
    for plain_text in [false, true] {
        let (mut app, _) = App::new();
        app.tab.doc = energy_profile_scheme();
        let arrow = app.tab.doc.arrows[0].clone();
        let reaction = app.tab.doc.reactions[0].clone();
        let graphic = app.tab.doc.graphics[0].clone();
        app.tab.selected = vec![graphic.id];
        let bytes = native_clipboard_snapshot(&app);
        app.tab.doc.delete(&[arrow.id, graphic.id]);
        assert_eq!(app.tab.doc.next_id(), arrow.id);
        app.tab.doc.arrows.push(arrow.clone());
        app.tab.doc.reactions.push(reaction);
        assert!(crate::app::xtb::ts::profile::source_current(
            &app.tab.doc,
            graphic.energy_profile.as_deref().unwrap()
        ));
        paste_native_snapshot(&mut app, &bytes, plain_text);
        assert_eq!(app.tab.doc.arrows.len(), 1);
        assert_eq!(app.tab.doc.arrows[0].id, arrow.id);
        let profile = app.tab.doc.graphics[0].energy_profile.as_deref().unwrap();
        assert!(!profile.linked);
        assert_eq!(profile.source, None);
    }
}

#[test]
fn missing_clipboard_source_cannot_bind_to_an_arrow_created_with_the_same_id() {
    use reshiki::{
        arrows::{ArrowStyle, Preset},
        document::Arrow,
    };
    let (mut app, _) = App::new();
    app.tab.doc = energy_profile_scheme();
    let source = app.tab.doc.arrows[0].id;
    let profile = app.tab.doc.graphics[0].id;
    let unrelated = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        unrelated,
        Point::new(500., 0.),
        Point::new(620., 0.),
        Preset::Forward,
        ArrowStyle::default(),
    ));
    app.tab.selected = vec![profile, unrelated];
    let bytes = native_clipboard_snapshot(&app);
    app.tab.doc.clear_content();
    let filler = app.tab.doc.add_atom("N", Point::default());
    app.tab
        .doc
        .atoms
        .iter_mut()
        .find(|atom| atom.id == filler)
        .unwrap()
        .id = source - 1;
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        PasteOutcome::from_native_json(&bytes),
    );
    assert!(!app.error, "{}", app.status);
    assert_eq!(app.tab.doc.arrows[0].id, source);
    let profile = app.tab.doc.graphics[0].energy_profile.as_deref().unwrap();
    assert!(!profile.linked);
    assert_eq!(profile.source, None);
}

#[tokio::test]
async fn chemdraw_paste_keeps_all_authored_vectors_through_labels_undo_and_redo() {
    let engine = reshiki::engine::LocalEngine::in_process();
    for (name, format, native) in [
        (
            "chemdraw-clipboard-layout/valid-layout.cdxml",
            "cdxml",
            false,
        ),
        ("chemdraw-clipboard-layout/valid-layout.cdx", "cdx", false),
        (
            "chemdraw-clipboard-layout/missing-bond-length.cdxml",
            "cdxml",
            false,
        ),
        (
            "chemdraw-clipboard-layout/missing-bond-length.drawing.cds",
            "cdx",
            false,
        ),
        (
            "passive-drawing-geometry/unsettled-native.rsk",
            "reshiki",
            true,
        ),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name);
        let (part, warnings) =
            reshiki::formats::read_with_warnings(std::fs::read(path).unwrap(), format, &engine)
                .await
                .unwrap();
        let points = drawing_points(&part);
        let (mut app, _) = App::new();
        app.tab.doc = Document::default();
        app.tab.doc.drawing_style.bond_length_pt = 24.;
        app.tab.doc.drawing_style.bond_length_world = 70.;
        app.tab.doc.add_atom("O", Point::new(-160., 40.));
        app.tab.busy = false;
        app.viewport = crate::MIN_DESKTOP_SIZE;
        let before = app.tab.doc.clone();
        assert_ne!(
            before.drawing_style.bond_length_pt,
            part.drawing_style.bond_length_pt
        );
        app.clipboard_read(
            app.tab.file_epoch,
            app.tab.revision,
            Ok(PasteOutcome {
                document: part,
                warnings,
                source: if native {
                    PasteSource::Native
                } else {
                    PasteSource::ChemDraw
                },
            }),
        );
        assert!(!app.error, "{name}: {}", app.status);
        let inserted = editing::selection(&app.tab.doc, &app.tab.selected);
        let actual = drawing_points(&inserted);
        assert_eq!(actual.len(), points.len(), "{name}");
        let offset = actual[0].offset(-points[0].x, -points[0].y);
        for (actual, source) in actual.iter().zip(&points) {
            assert!(
                actual.distance(source.offset(offset.x, offset.y)) < 0.001,
                "{name}: paste changed a relative drawing vector"
            );
        }
        let authored = drawing_points(&app.tab.doc);
        let _ = app.start_label_refresh();
        let key = app.tab.label_refresh.pending_key().unwrap();
        let labels = std::sync::Arc::new(
            reshiki::atom_labels::refresh::Refresh::calculate(&app.tab.doc, &Default::default())
                .unwrap(),
        );
        let _ = app.update(Message::LabelsReady(key, Ok(labels)));
        assert_eq!(drawing_points(&app.tab.doc), authored, "{name}");
        assert_eq!(app.tab.history.undo_frames().count(), 1);
        let _ = app.update(Message::Undo);
        assert_eq!(
            app.tab.doc, before,
            "{name}: Undo must restore the destination"
        );
        let _ = app.update(Message::Redo);
        assert_eq!(drawing_points(&app.tab.doc), authored, "{name}");
    }
}

#[test]
fn native_paste_preserves_authoritative_radicals_while_refreshing_labels() {
    let (mut app, _) = App::new();
    app.tab.doc = Document::default();
    app.tab.doc.add_atom("O", Point::new(-100., 0.));
    let mut part = Document::default();
    let carbon = part.add_atom("C", Point::new(20., 40.));
    let atom = part.atom_mut(carbon).unwrap();
    atom.no_implicit = true;
    atom.radical_electrons = 1;
    part.validate().unwrap();
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome::native(part)),
    );
    assert!(!app.error, "{}", app.status);
    let pasted = app.tab.doc.atom(app.tab.selected[0]).unwrap();
    assert!(pasted.no_implicit);
    assert_eq!(pasted.radical_electrons, 1);
    assert!(!pasted.singlet);
    assert_eq!(pasted.explicit_h, 0);
    assert_eq!(pasted.charge, 0);
    assert_eq!(app.tab.history.undo_frames().count(), 1);
}

#[tokio::test]
async fn pasted_iron_chelate_keeps_its_charges_when_labels_are_toggled() {
    use crate::app::atom_labels::Action;
    use iced::futures::StreamExt;

    for arrows in [false, true] {
        let (mut app, _) = App::new();
        app.appearance.dative_arrows = arrows;
        app.engine = reshiki::engine::LocalEngine::in_process();
        app.tab.busy = false;
        app.tab.doc = Document::default();
        let smiles = "[Fe+3]123(<-O=C(C)C=C(C)[O-]->1)(<-O=C(C)C=C(C)[O-]->2)<-O=C(C)C=C(C)[O-]->3";
        let mut stream = iced_runtime::task::into_stream(app.pasted(Some(smiles.into()))).unwrap();
        let Some(iced_runtime::Action::Output(message @ Message::EngineFinished { .. })) =
            stream.next().await
        else {
            panic!("Missing SMILES paste result");
        };
        let _ = app.update(message);
        assert!(!app.error, "{}", app.status);
        let pasted = app.tab.doc.clone();
        let mut charges: Vec<_> = pasted
            .atoms
            .iter()
            .filter(|a| a.charge != 0)
            .map(|a| {
                assert!(a.display.hide_charge);
                (a.element.as_str(), a.charge)
            })
            .collect();
        charges.sort_unstable();
        assert_eq!(charges, [("Fe", 3), ("O", -1), ("O", -1), ("O", -1)]);
        let contacts: Vec<_> = pasted.bonds.iter().filter(|b| b.is_dative()).collect();
        assert_eq!(contacts.len(), 6);
        for contact in contacts {
            assert_eq!(contact.display, if arrows { "plain" } else { "solid" });
            assert_eq!(pasted.atom(contact.a).unwrap().element, "O");
            assert_eq!(pasted.atom(contact.b).unwrap().element, "Fe");
        }
        let _ = app.update(Message::Labels(Action::Charges(true)));
        assert!(app.tab.doc.atoms.iter().all(|a| !a.display.hide_charge));
        assert!(!crate::app::chemistry_changed(&pasted, &app.tab.doc));
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, pasted);
    }
}

#[tokio::test]
async fn smiles_paste_and_import_keep_unspecified_alkenes_after_insertion() {
    use iced::futures::StreamExt;

    for paste in [false, true] {
        let (mut app, _) = App::new();
        app.engine = reshiki::engine::LocalEngine::in_process();
        app.tab.busy = false;
        app.tab.doc = Document::default();
        app.tab.doc.add_atom("O", Point::new(-100., 0.));
        let task = if paste {
            app.pasted(Some("CC=CC".into()))
        } else {
            app.imports.set_text("CC=CC");
            app.insert_input()
        };
        let mut stream = iced_runtime::task::into_stream(task).unwrap();
        let Some(iced_runtime::Action::Output(message @ Message::EngineFinished { .. })) =
            stream.next().await
        else {
            panic!("Missing SMILES import result");
        };
        let _ = app.update(message);
        assert!(!app.error, "{}", app.status);
        assert_eq!(app.tab.doc.atoms.len(), 5);
        assert_eq!(app.tab.selected.len(), 4);
        let bond = app
            .tab
            .doc
            .bonds
            .iter()
            .find(|bond| bond.order == 2)
            .unwrap();
        assert!(bond.stereo_authoritative);
        assert_eq!(bond.stereo, None);
        assert_eq!(bond.display, "plain");
        assert_eq!(
            reshiki::chemistry::stereo_lint::undefined(&app.tab.doc).bonds,
            [(bond.a, bond.b)]
        );
        let identity = reshiki::naming::selected_identity(&app.tab.doc, &app.tab.selected).unwrap();
        assert_eq!(identity.smiles, "CC=CC");
        assert_eq!(
            reshiki::naming::generate_name(&identity, reshiki::naming::Cancel::default())
                .await
                .unwrap()
                .title,
            "but-2-ene"
        );
    }
}

#[test]
fn copy_as_drops_stale_selection_revision_and_epoch_before_publication() {
    for stale in ["selection", "revision", "epoch"] {
        let (mut app, _) = App::new();
        let atom = app.tab.doc.add_atom("O", Point::default());
        app.tab.selected = vec![atom];
        let key = copy_key(&app);
        app.copy_as_busy = true;
        app.tab.clipboard_busy = true;
        match stale {
            "selection" => app.tab.selected.clear(),
            "revision" => app.tab.revision += 1,
            _ => app.tab.file_epoch += 1,
        }
        let before = app.tab.doc.clone();
        let selected = app.tab.selected.clone();
        app.status = "Current drawing".into();
        let task = app.copy_as_prepared(key, Err("old conversion failed".into()));
        assert_eq!(task.units(), 0);
        assert!(!app.copy_as_busy && !app.tab.clipboard_busy);
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.selected, selected);
        assert!(!app.tab.history.can_undo());
        if stale == "epoch" {
            assert_eq!(app.status, "Current drawing");
        } else {
            assert!(app.status.contains("Clipboard unchanged"));
        }
    }
}

#[test]
fn copy_as_conversion_failure_is_nonmutating_and_retains_the_error() {
    let (mut app, _) = App::new();
    app.tab.doc.add_atom("O", Point::default());
    let before = app.tab.doc.clone();
    let key = copy_key(&app);
    app.copy_as_busy = true;
    app.tab.clipboard_busy = true;
    assert_eq!(
        app.copy_as_prepared(key, Err("Unsupported bond".into()))
            .units(),
        0
    );
    assert_eq!(app.tab.doc, before);
    assert!(app.error && app.status.contains("Unsupported bond"));
    assert!(app.status.contains("Clipboard unchanged"));
    assert!(!app.copy_as_busy && !app.tab.clipboard_busy);
}

#[tokio::test]
async fn strict_text_label_copy_refusal_keeps_the_clipboard_and_names_the_copy_shortcut() {
    use iced::futures::StreamExt;

    for format in [CopyFormat::Cdxml, CopyFormat::Cdx] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let left = app.tab.doc.add_atom("*", Point::default());
        app.tab.doc.atom_mut(left).unwrap().display.variable = Some("MeO".into());
        let right = app.tab.doc.add_atom("C", Point::new(42., 0.));
        app.tab.doc.add_bond(left, right, 1, "plain");
        app.tab.selected = app.tab.doc.all_ids();
        let before = app.tab.doc.clone();
        let selected = app.tab.selected.clone();
        let task = app.copy_as(format);
        if !format.available() {
            // A headless Linux process has no binary CDX clipboard transport.
            // Its existing UI guard refuses synchronously before conversion.
            assert_eq!(format, CopyFormat::Cdx);
            assert_eq!(task.units(), 0);
            assert_eq!(app.status, format.unavailable_reason(&before).unwrap());
        } else {
            let mut stream = iced_runtime::task::into_stream(task)
                .expect("An available format starts asynchronous conversion");
            let Some(iced_runtime::Action::Output(Message::CopyAsPrepared(key, result))) =
                stream.next().await
            else {
                panic!("Expected conversion failure before clipboard publication");
            };
            assert!(result.is_err());
            assert_eq!(app.copy_as_prepared(key, *result).units(), 0);
            assert!(app.status.contains("text label “MeO”"));
            assert!(app.status.contains(&super::super::shortcuts::keys(
                iced::keyboard::Modifiers::COMMAND,
                "C"
            )));
            assert!(app.status.contains("Save as .rsk keeps everything"));
            assert!(app.status.ends_with("Clipboard unchanged"));
            assert!(!app.status.contains("Invalid") && !app.status.contains("ring"));
        }
        assert!(app.error);
        assert!(!app.copy_as_busy && !app.tab.clipboard_busy);
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.selected, selected);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn copy_as_work_and_receipts_stay_with_the_originating_tab() {
    use crate::app::tabs::tests::Front;
    for closed in [false, true] {
        for preparing in [false, true] {
            let (mut app, _) = App::new();
            app.tab.busy = false;
            app.tab.doc.add_atom("O", Point::default());
            app.tab.saved = app.tab.doc.clone();
            let id = app.tab.id;
            let key = copy_key(&app);
            app.copy_as_busy = true;
            app.tab.clipboard_busy = true;
            if closed {
                let _ = app.close_active_tab();
            }
            let front = Front::new(&mut app);
            assert!(app.clipboard_working());
            let message = if preparing {
                Message::CopyAsPrepared(key, Box::new(Err("No structure output".into())))
            } else {
                Message::CopyAsWritten(key, Ok(vec!["Retained format warning".into()]))
            };
            let _ = app.update(Message::Tab(id, Box::new(message)));
            front.assert_unchanged(&app);
            assert!(!app.copy_as_busy);
            if !closed {
                let source = app.tabs.background.iter().find(|tab| tab.id == id).unwrap();
                assert!(!source.clipboard_busy);
                assert_eq!(source.doc.atoms.len(), 1);
                assert!(source.status.contains(if preparing {
                    "No structure output"
                } else {
                    "Retained format warning"
                }));
            }
        }
    }
}

#[test]
fn copy_as_uses_one_snapshot_without_changing_selection_or_undo() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let carbon = app.tab.doc.add_atom("C", Point::default());
    app.tab.doc.add_atom("O", Point::new(240., 0.));
    app.tab.selected = vec![carbon];
    let before = app.tab.doc.clone();
    let task = app.copy_as(CopyFormat::Smiles);
    assert!(task.units() > 0);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.selected, [carbon]);
    assert!(!app.tab.history.can_undo());
    assert!(app.copy_as_busy && app.tab.clipboard_busy);
    assert_eq!(app.copy_as(CopyFormat::Mol).units(), 0);
}

fn text_shortcut(app: &mut App, character: &str) -> Task<Message> {
    use crate::app::shortcuts::{Action, key_message};
    use iced::keyboard::{Key, Modifiers};

    let key = Key::Character(character.into());
    let message = key_message(&key, &key, Modifiers::COMMAND | Modifiers::ALT).unwrap();
    let Message::Shortcut(action @ Action::CopyText(_)) = message else {
        panic!("Expected the chemical text shortcut");
    };
    app.shortcut_action(action)
}

async fn prepared_text(task: Task<Message>) -> (CopyAsKey, PreparedCopy) {
    use iced::futures::StreamExt;

    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    let Some(iced_runtime::Action::Output(Message::CopyAsPrepared(key, result))) =
        stream.next().await
    else {
        panic!("Expected the prepared chemical text");
    };
    (key, result.unwrap())
}

#[tokio::test]
async fn copy_as_name_uses_the_local_generator_and_rejects_partial_or_reaction_selection() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let first = app.tab.doc.add_atom("C", Point::default());
    let second = app.tab.doc.add_atom("C", Point::new(42., 0.));
    let oxygen = app.tab.doc.add_atom("O", Point::new(84., 0.));
    app.tab.doc.add_bond(first, second, 1, "plain");
    app.tab.doc.add_bond(second, oxygen, 1, "plain");
    app.tab.selected = vec![first, second];
    assert_eq!(app.copy_as(CopyFormat::Name).units(), 0);
    assert!(app.error && app.status.contains("charge-balanced salt"));
    app.tab.selected = app.tab.doc.all_ids();
    let before = app.tab.doc.clone();
    let task = app.copy_as(CopyFormat::Name);
    assert_eq!(app.status, "Preparing Name for the clipboard…");
    assert!(app.copy_as_busy && app.tab.clipboard_busy);
    let (key, copy) = prepared_text(task).await;
    assert_eq!(copy, reshiki::clipboard::prepare_name("ethanol".into()));
    app.copy_as_written(key, Ok(copy.notices));
    assert_eq!(app.status, "Selection copied as Name");
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());

    app.tab.doc = text_reaction();
    app.tab.selected.clear();
    assert_eq!(app.copy_as(CopyFormat::Name).units(), 0);
    assert!(app.error && app.status.contains("charge-balanced salt"));
    assert!(!app.copy_as_busy && !app.tab.clipboard_busy);
}

#[tokio::test]
async fn alt_c_shortcut_copies_selected_molecular_smiles_with_existing_statuses() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let carbon = app.tab.doc.add_atom("C", Point::default());
    let oxygen = app.tab.doc.add_atom("O", Point::new(42., 0.));
    app.tab.doc.add_bond(carbon, oxygen, 1, "plain");
    app.tab.doc.add_atom("N", Point::new(240., 0.));
    app.tab.selected = vec![carbon, oxygen];
    let before = app.tab.doc.clone();
    let selected = app.tab.selected.clone();

    let task = text_shortcut(&mut app, "c");
    assert_eq!(app.status, "Preparing SMILES for the clipboard…");
    assert!(app.copy_as_busy && app.tab.clipboard_busy);
    let (key, copy) = prepared_text(task).await;
    assert_eq!(key.format, CopyFormat::Smiles);
    assert_eq!(copy.format, CopyFormat::Smiles);
    assert_eq!(copy.text(), Some("CO"));
    app.copy_as_written(key, Ok(copy.notices));
    assert_eq!(app.status, "Selection copied as SMILES");
    assert!(!app.copy_as_busy && !app.tab.clipboard_busy && !app.error);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.selected, selected);
    assert!(!app.tab.history.can_undo());
}

fn text_reaction() -> Document {
    use reshiki::document::Arrow;

    let mut doc = Document::default();
    let carbon = doc.add_atom("C", Point::default());
    let oxygen = doc.add_atom("O", Point::new(42., 0.));
    doc.add_bond(carbon, oxygen, 1, "plain");
    doc.add_atom("O", Point::new(240., 0.));
    doc.arrows.push(Arrow::new(
        doc.next_id(),
        Point::new(90., 0.),
        Point::new(150., 0.),
        Default::default(),
        Default::default(),
    ));
    doc
}

#[tokio::test]
async fn alt_c_shortcut_copies_defined_and_inferred_reactions_as_chemdoodle_json() {
    for defined in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = text_reaction();
        if defined {
            app.tab.doc.reactions = vec![
                reshiki::reactions::copy_reaction(&app.tab.doc, &app.tab.doc)
                    .unwrap()
                    .unwrap(),
            ];
        }
        app.tab.selected = app.tab.doc.all_ids();
        let before = app.tab.doc.clone();
        let selected = app.tab.selected.clone();

        let task = text_shortcut(&mut app, "c");
        assert_eq!(
            app.status,
            "Preparing ChemDoodle JSON · reaction for the clipboard…"
        );
        let (key, copy) = prepared_text(task).await;
        assert_eq!(key.format, CopyFormat::ChemDoodleReaction);
        assert_eq!(copy.format, CopyFormat::ChemDoodleReaction);
        let json: serde_json::Value = serde_json::from_str(copy.text().unwrap()).unwrap();
        assert_eq!(json["m"].as_array().unwrap().len(), 2);
        assert_eq!(json["m"][0]["a"].as_array().unwrap().len(), 2);
        assert_eq!(json["m"][1]["a"].as_array().unwrap().len(), 1);
        assert_eq!(json["s"][0]["rs"], serde_json::json!(["a1"]));
        assert_eq!(json["s"][0]["ps"], serde_json::json!(["a3"]));
        app.copy_as_written(key, Ok(copy.notices));
        assert!(
            app.status
                .starts_with("Selection copied as ChemDoodle JSON · reaction · Review details")
        );
        assert!(
            app.status
                .contains("Captions, drawing styles and other artwork")
        );
        assert!(!app.error && !app.copy_as_busy && !app.tab.clipboard_busy);
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.selected, selected);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn alt_c_shortcut_keeps_selection_and_busy_refusals_and_rejects_ambiguous_reactions() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    assert_eq!(text_shortcut(&mut app, "c").units(), 0);
    assert_eq!(app.status, "Select a structure to copy");
    app.tab.doc = text_reaction();
    app.tab.selected = app.tab.doc.all_ids();
    app.native_copy_busy = true;
    assert_eq!(text_shortcut(&mut app, "c").units(), 0);
    assert_eq!(app.status, "A clipboard operation is already in progress");
    app.native_copy_busy = false;
    app.tab.doc.atoms[2].position.x = 120.;
    let before = app.tab.doc.clone();
    assert_eq!(text_shortcut(&mut app, "c").units(), 0);
    assert!(app.error && app.status.contains("arrow midpoint"));
    assert!(!app.copy_as_busy && !app.tab.clipboard_busy);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[tokio::test]
async fn alt_o_and_copy_as_smiles_keep_their_existing_formats_and_reaction_refusal() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = text_reaction();
    app.tab.selected = app.tab.doc.all_ids();
    assert_eq!(app.copy_as(CopyFormat::Smiles).units(), 0);
    assert_eq!(
        app.status,
        "For molecular formats, select a molecule from the reaction."
    );
    assert_eq!(text_shortcut(&mut app, "o").units(), 0);
    assert_eq!(
        app.status,
        "For molecular formats, select a molecule from the reaction."
    );
    app.tab.selected = app
        .tab
        .doc
        .atoms
        .iter()
        .take(2)
        .map(|atom| atom.id)
        .collect();
    let task = text_shortcut(&mut app, "o");
    assert_eq!(app.status, "Preparing MOL for the clipboard…");
    let (key, copy) = prepared_text(task).await;
    assert_eq!(key.format, CopyFormat::Mol);
    assert_eq!(copy.format, CopyFormat::Mol);
    assert!(copy.text().unwrap().contains("M  END"));
}

#[test]
fn an_ordinary_copy_outliving_its_tab_cannot_overtake_a_new_copy_as() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let atom = app.tab.doc.add_atom("O", Point::default());
    app.tab.selected = vec![atom];
    app.tab.saved = app.tab.doc.clone();
    let (id, epoch, revision) = (app.tab.id, app.tab.file_epoch, app.tab.revision);
    let _task = app.copy_native(false, false, None);
    assert!(app.native_copy_busy);
    let _ = app.close_active_tab();
    app.tab.doc.add_atom("N", Point::default());
    assert_eq!(app.copy_as(CopyFormat::Smiles).units(), 0);
    assert!(!app.copy_as_busy);
    let before = app.tab.doc.clone();
    let _ = app.update(Message::Tab(
        id,
        Box::new(Message::ClipboardWritten {
            epoch,
            revision,
            cut_ids: vec![],
            result: success(),
        }),
    ));
    assert!(!app.native_copy_busy);
    assert_eq!(app.tab.doc, before);
    assert!(app.copy_as(CopyFormat::Smiles).units() > 0);
}
use reshiki::engine::Response;

fn success() -> Result<CopyReceipt, String> {
    Ok(CopyReceipt {
        outcome: CopyOutcome {
            external_editable: true,
            embedded: true,
            image_only: false,
            notices: vec![],
        },
        scope: "selection",
        publication: false,
    })
}

#[test]
fn background_clipboard_reads_and_cuts_keep_the_front_unchanged() {
    use crate::app::tabs::{Action, tests::Front};
    for cut in [false, true] {
        for stale in [false, true] {
            let (mut app, _) = App::new();
            app.tab.busy = false;
            app.tab.doc.add_atom("N", Point::default());
            let (id, epoch, revision) = (app.tab.id, app.tab.file_epoch, app.tab.revision);
            let cut_ids = app.tab.doc.all_ids();
            app.tab.clipboard_busy = true;
            if stale {
                let before = app.tab.doc.clone();
                app.tab.doc.add_atom("C", Point::new(42., 0.));
                app.changed(before);
            }
            let before = app.tab.doc.clone();
            let front = Front::new(&mut app);
            let mut part = Document::default();
            part.add_atom("O", Point::default());
            let message = if cut {
                Message::ClipboardWritten {
                    epoch,
                    revision,
                    cut_ids,
                    result: success(),
                }
            } else {
                Message::ClipboardRead {
                    epoch,
                    revision,
                    result: Box::new(Ok(part.into())),
                }
            };
            let _ = app.update(Message::Tab(id, Box::new(message)));
            front.assert_unchanged(&app);
            assert!(!app.tabs.background[0].clipboard_busy);
            let _ = app.update(Message::Tabs(Action::Select(id)));
            if stale {
                assert_eq!(app.tab.doc, before);
                assert!(app.status.contains("changed"));
            } else {
                assert_ne!(app.tab.doc, before);
                assert!(app.status.contains(if cut { "cut" } else { "pasted" }));
                let _ = app.update(Message::Undo);
                assert_eq!(app.tab.doc, before);
                assert!(!app.tab.history.can_undo());
            }
        }
    }
}

#[test]
fn successful_picture_fallback_has_a_concise_status_and_retains_details() {
    let (mut app, _) = App::new();
    app.clipboard_written(
        app.tab.file_epoch,
        app.tab.revision,
        vec![],
        Ok(CopyReceipt {
            outcome: CopyOutcome {
                external_editable: false,
                embedded: false,
                image_only: false,
                notices: vec!["Unsupported projected wedge style".into()],
            },
            scope: "full drawing",
            publication: false,
        }),
    );
    assert!(!app.error);
    assert!(
        app.status
            .lines()
            .next()
            .is_some_and(|s| s.len() < 110 && s.contains("Copied"))
    );
    assert!(app.status.contains("Unsupported projected wedge style"));
}

#[test]
fn cut_warns_only_when_it_removes_results_and_undo_recovers_them() {
    use reshiki::{
        models3d::{ForceField, Model3d, Placed},
        science,
    };
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let doc = &mut app.tab.doc;
    let id = doc.add_atom("O", Point::default());
    let other = doc.add_atom("N", Point::new(120., 0.));
    doc.models.push(Model3d::new(
        doc,
        vec![Placed { id, xyz: [0.; 3] }],
        vec![],
        ForceField::Mmff94s,
    ));
    let launch = science::launch(doc, id, 0, 1).unwrap();
    let result = serde_json::from_value(serde_json::json!({
        "frame": launch.frame.hash(), "task": "energy", "settings": {"imported": {}},
        "provenance": {"program": "test", "source": {"imported": {
            "format": "test", "file_name": "water.out", "job": 0
        }}}, "status": "converged", "energy_hartree": -75.0,
    }))
    .unwrap();
    science::attach(doc, &launch, vec![], result).unwrap();
    let epoch = app.tab.file_epoch;
    app.clipboard_written(epoch, app.tab.revision, vec![other], success());
    assert!(!app.status.contains("Calculation results"));
    let before = app.tab.doc.clone();
    app.set_selection(vec![id]);
    assert!(app.native_copy_snapshot().science.results.is_empty());
    app.clipboard_written(epoch, app.tab.revision, vec![id], success());
    assert!(app.tab.doc.science.results.is_empty());
    assert!(
        app.status.contains("Calculation results removed"),
        "{}",
        app.status
    );
    assert!(app.status.contains("Undo to restore"));
    app.step_history(false);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.doc.science.results.len(), 1);
}

#[tokio::test]
#[cfg(not(target_arch = "wasm32"))]
async fn both_cuts_of_a_cp_line_remove_the_ligand_and_metal_they_copy() {
    use iced::futures::StreamExt;

    let mut doc = Document::default();
    let (fe, ring) = crate::canvas::add_cp_ring(&mut doc, Point::default());
    let methyl = doc.add_atom("C", Point::new(120., 0.));
    doc.add_bond(ring[0], methyl, 1, "plain");
    let complex = doc.all_ids();
    let chloride = doc.add_atom("Cl", Point::new(0., 200.));
    doc.add_bond(chloride, fe, 5, "plain");

    for native in [true, false] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = doc.clone();
        app.set_selection(vec![ring[2], fe]);
        let copied = if native {
            let copied = app.native_copy_snapshot();
            let ids = app.cut_ids();
            app.clipboard_written(app.tab.file_epoch, app.tab.revision, ids, success());
            copied
        } else {
            let mut stream = iced_runtime::task::into_stream(app.copy_native_text(true)).unwrap();
            let Some(iced_runtime::Action::Clipboard(iced_runtime::clipboard::Action::Write {
                contents,
                ..
            })) = stream.next().await
            else {
                panic!("Cut writes its drawing as text");
            };
            let json = editing::clipboard_json(&contents).unwrap();
            let outcome = PasteOutcome::from_native_json(json.as_bytes()).unwrap();
            outcome.document
        };
        assert_eq!(copied.all_ids(), complex, "native {native}");
        assert_eq!(app.tab.doc.all_ids(), [chloride], "native {native}");
        assert!(app.status.starts_with("Selection cut"), "{}", app.status);
        let _ = app.update(Message::Undo);
        assert_eq!(app.tab.doc, doc);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn cutting_an_attachment_point_keeps_the_atoms_copied_with_it() {
    let (mut app, _) = App::new();
    app.tab.doc = Document::default();
    let doc = &mut app.tab.doc;
    let a = doc.add_atom("C", Point::default());
    let b = doc.add_atom("C", Point::new(42., 0.));
    doc.add_bond(a, b, 2, "plain");
    let kind = reshiki::attachments::Kind::MultiCenter;
    let point = reshiki::attachments::add(doc, &[a, b], kind).unwrap();
    app.set_selection(vec![point]);
    assert_eq!(app.native_copy_snapshot().atoms.len(), 3);
    assert_eq!(app.cut_ids(), [point]);
}

#[test]
fn cut_waits_for_success_and_refuses_stale_completion() {
    let (mut app, _) = App::new();
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("O", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    let before = app.tab.doc.clone();
    let (epoch, revision) = (app.tab.file_epoch, app.tab.revision);
    app.clipboard_written(epoch, revision, vec![a, b], Err("Write failed".into()));
    assert_eq!(app.tab.doc, before);
    app.clipboard_written(epoch.wrapping_add(1), revision, vec![a, b], success());
    assert_eq!(app.tab.doc, before);
    app.clipboard_written(epoch, revision.wrapping_add(1), vec![a, b], success());
    assert_eq!(app.tab.doc, before);
    // A changed selection must not change the pending Cut's snapshot.
    app.tab.selected = vec![a];
    app.clipboard_written(epoch, revision, vec![b], success());
    assert!(app.tab.doc.atom(a).is_some());
    assert!(app.tab.doc.atom(b).is_none());
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn paste_is_atomic_and_stale_data_does_not_replace_newer_work() {
    let (mut app, _) = App::new();
    let mut part = Document::default();
    let a = part.add_atom("N", Point::default());
    let b = part.add_atom("C", Point::new(42., 0.));
    part.add_bond(a, b, 1, "plain");
    let before = app.tab.doc.clone();
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision.wrapping_add(1),
        Ok(part.clone().into()),
    );
    assert_eq!(app.tab.doc, before);
    app.clipboard_read(app.tab.file_epoch, app.tab.revision, Ok(part.into()));
    assert_eq!(app.tab.doc.atoms.len(), before.atoms.len() + 2);
    assert_eq!(app.tab.selected.len(), 2);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn native_path_paste_keeps_explicit_node_types() {
    use reshiki::graphics::{Graphic, PathNodeType};
    let (mut app, _) = App::new();
    let mut graphic = Graphic::pen_curve(
        1,
        Point::default(),
        Point::new(80., 20.),
        Default::default(),
    );
    graphic
        .append_pen_node(Point::new(160., 0.), Some(Point::new(180., 30.)))
        .unwrap();
    graphic.set_path_node_type(3, PathNodeType::Corner).unwrap();
    app.tab.doc.graphics.push(graphic);
    let part = editing::selection(&app.tab.doc, &[1]);
    let part = Document::from_native_file(&part.file_json().unwrap()).unwrap();
    let before = app.tab.doc.clone();
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome::native(part)),
    );
    assert_eq!(app.tab.doc.graphics.len(), 2);
    assert_eq!(
        app.tab.doc.graphics[1].node_types,
        before.graphics[0].node_types
    );
    assert_eq!(app.tab.doc.graphics[1].node_types[1], PathNodeType::Corner);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn native_arrow_paste_keeps_interior_nodes() {
    use reshiki::arrows::{ArrowStyle, Preset};
    let (mut app, _) = App::new();
    let mut arrow = reshiki::document::Arrow::new(
        1,
        Point::default(),
        Point::new(160., 0.),
        Preset::Curved,
        ArrowStyle::default(),
    );
    arrow.insert_node(Point::new(80., 80.)).unwrap();
    app.tab.doc.arrows.push(arrow);
    let part = editing::selection(&app.tab.doc, &[1]);
    let part = Document::from_native_file(&part.file_json().unwrap()).unwrap();
    let before = app.tab.doc.clone();
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome::native(part)),
    );
    let [original, pasted] = app.tab.doc.arrows.as_slice() else {
        panic!("One pasted arrow");
    };
    let shift = |p: Point| Point::new(p.x - original.start.x, p.y - original.start.y);
    let relative = |a: &reshiki::document::Arrow| {
        let offset = a.start;
        a.nodes
            .iter()
            .map(|n| {
                (
                    n.kind,
                    Point::new(n.point.x - offset.x, n.point.y - offset.y),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(relative(pasted).len(), 1);
    assert_eq!(relative(pasted)[0].0, relative(original)[0].0);
    assert!(
        relative(pasted)[0]
            .1
            .distance(shift(original.nodes[0].point))
            < 0.001
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn reshiki_pastes_keep_palette_colors_and_other_sources_stay_exact() {
    use reshiki::palette::{Color, Hue, Row};
    let (mut app, _) = App::new();
    let a = app.tab.doc.add_atom("C", Point::default());
    let b = app.tab.doc.add_atom("O", Point::new(42., 0.));
    app.tab.doc.add_bond(a, b, 1, "plain");
    app.tab.doc.bonds[0].color = Color::Palette(Hue::Teal, Row::Strong);
    let part = editing::selection(&app.tab.doc, &[a, b]);
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome::native(part.clone())),
    );
    assert_eq!(app.tab.doc.bonds[1].color, app.tab.doc.bonds[0].color);
    assert!(
        app.tab.doc.atoms[2..]
            .iter()
            .all(|a| !a.display.color_override)
    );
    // The same drawing from ChemDraw keeps its source appearance.
    app.tab.doc.canvas_theme = reshiki::canvas_theme::CanvasTheme::Dark;
    let teal = reshiki::palette::Palette::of(&part).rgb(part.bonds[0].color);
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome {
            document: reshiki::canvas_theme::resolved_document(&part).into_owned(),
            warnings: vec![],
            source: PasteSource::ChemDraw,
        }),
    );
    assert_eq!(app.tab.doc.bonds[2].color, Color::Custom(teal));
    assert!(
        app.tab.doc.atoms[4..]
            .iter()
            .all(|a| a.display.color_override)
    );
}

#[test]
fn external_metadata_warnings_remain_visible_after_paste_and_file_import() {
    let warning = "External reaction roles and condition references are not retained";
    let mut doc = Document::default();
    doc.add_atom("O", Point::default());
    let (mut app, _) = App::new();
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome {
            document: doc.clone(),
            warnings: vec![warning.into()],
            source: PasteSource::Unstyled,
        }),
    );
    assert!(app.status.starts_with("Editable drawing pasted"));
    assert!(app.status.contains(warning));
    assert!(!app.error);
    for kind in [
        Job::Import,
        Job::ImportFile("oxygen.mol".into()),
        Job::Insert,
    ] {
        let _ = app.update(Message::EngineDone {
            revision: app.tab.revision,
            kind,
            result: Box::new(Ok(Response {
                document: Some(doc.clone()),
                analysis: None,
                output: None,
                engine_version: "test".into(),
                warnings: vec![warning.into()],
            })),
        });
        assert!(app.status.contains(warning));
        assert!(!app.error);
    }
}

#[test]
fn engine_insert_reports_exhausted_ids_without_changing_drawing_or_controls() -> Result<(), String>
{
    let (mut app, _) = App::new();
    app.tab.doc.add_atom("O", Point::new(120., 80.));
    app.tab.doc.atoms[0].id = u64::MAX - 1;
    app.tab.doc.validate()?;
    let before = app.tab.doc.clone();
    let mut document = Document::default();
    document.add_atom("N", Point::default());
    let mut attempted = before.clone();
    assert!(editing::append(&mut attempted, &document, Point::default()).is_empty());
    assert_eq!(attempted, before);
    app.tab.selected = before.all_ids();
    app.tool = Tool::Text;
    app.tab.camera.center = Point::new(320., -80.);
    app.tab.camera.zoom = 2.;
    app.tab.busy = true;
    let selected = app.tab.selected.clone();
    let camera = app.tab.camera;
    let revision = app.tab.revision;
    let history = (
        app.tab.history.can_undo(),
        app.tab.history.can_redo(),
        app.tab.history.frames(),
    );
    let notice = "Keep the preview details";
    app.tab.chemistry_notice = Some(notice.into());

    let _ = app.update(Message::EngineDone {
        revision,
        kind: Job::Insert,
        result: Box::new(Ok(Response {
            document: Some(document),
            analysis: None,
            output: None,
            engine_version: "test".into(),
            warnings: vec!["Source layout retained".into()],
        })),
    });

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
    assert_eq!(app.status, "Could not insert structure");
    assert_eq!(app.tab.chemistry_notice.as_deref(), Some(notice));
    assert!(!app.tab.busy);
    assert_eq!(app.tool, Tool::Text);
    assert_eq!(app.tab.camera.center, camera.center);
    assert_eq!(app.tab.camera.zoom, camera.zoom);
    Ok(())
}

#[test]
fn engine_insert_keeps_placement_selection_status_and_one_undo() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let existing = app.tab.doc.add_atom("O", Point::new(-160., 40.));
    app.tab.selected = vec![existing];
    app.tab.camera.center = Point::new(320., -80.);
    let before = app.tab.doc.clone();
    let mut document = Document::default();
    document.add_atom("N", Point::new(10., 20.));
    document.add_atom("O", Point::new(52., 20.));
    let center = editing::center(&document, &document.all_ids());
    let (_, existing_max) = before.bounds();
    let (insert_min, _) = document.bounds();
    let offset = Point::new(
        existing_max.x + before.drawing_style.bond_length_world - insert_min.x,
        app.tab.camera.center.y - center.y,
    );

    let _ = app.update(Message::EngineDone {
        revision: app.tab.revision,
        kind: Job::Insert,
        result: Box::new(Ok(Response {
            document: Some(document.clone()),
            analysis: None,
            output: None,
            engine_version: "test".into(),
            warnings: vec!["Source layout retained".into()],
        })),
    });

    let inserted = &app.tab.doc.atoms[1..];
    for (inserted, original) in inserted.iter().zip(&document.atoms) {
        assert_eq!(
            inserted.position,
            original.position.offset(offset.x, offset.y)
        );
    }
    assert_eq!(
        app.tab.selected,
        inserted.iter().map(|atom| atom.id).collect::<Vec<_>>()
    );
    assert_eq!(app.tab.selected.len(), 2);
    assert_eq!(app.tab.history.undo_frames().count(), 1);
    assert_eq!(app.tab.history.frames(), 1);
    assert!(!app.error);
    let status = "Structure inserted · Drag to position · Source layout retained";
    assert_eq!(app.status, status);
    assert_eq!(app.tool, Tool::Select);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.can_undo());
}

#[test]
fn foreign_paste_follows_the_drawings_label_settings_in_one_undo_step() {
    let part = || {
        let mut part = Document::default();
        let a = part.add_atom("N", Point::default());
        let b = part.add_atom("C", Point::new(42., 0.));
        part.add_bond(a, b, 1, "plain");
        part
    };
    let overrides = |app: &App| {
        app.tab
            .selected
            .iter()
            .map(|id| app.tab.doc.atom(*id).unwrap().display.stereo.show)
            .collect::<Vec<_>>()
    };
    let (mut app, _) = App::new();
    app.tab.doc.atom_labels.stereo = true;
    app.tab.doc.atom_labels.dl_descriptors = true;
    let before = app.tab.doc.clone();
    app.clipboard_read(app.tab.file_epoch, app.tab.revision, Ok(part().into()));
    assert_eq!(overrides(&app), [None, None]);
    assert!(app.tab.doc.bonds.iter().all(|b| b.indicator.show.is_none()));
    assert_eq!(app.tab.doc.atom_labels, before.atom_labels);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);

    // A ReShiki drawing keeps the appearance it was copied with.
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome::native(part())),
    );
    assert_eq!(overrides(&app), [Some(false), Some(false)]);
}

#[test]
fn one_office_selection_keeps_three_placements_through_undo_and_redo() {
    // PowerPoint can place the same image several times in one selection.
    // The reader hands the editor one drawing in slide coordinates.
    let mut drawing = Document::default();
    for (x, y) in [(24., 24.), (640.75, 59.), (1257.5, -192.625)] {
        let a = drawing.add_atom("C", Point::new(x, y));
        let b = drawing.add_atom("C", Point::new(x + 24., y));
        drawing.add_bond(a, b, 1, "plain");
    }
    let original = drawing_points(&drawing);
    let notice = "Restored 3 editable drawings from Office";
    let mut outcome = PasteOutcome::native(drawing);
    outcome.warnings.push(notice.into());
    let (mut app, _) = App::new();
    app.tab.doc.add_atom("Cl", Point::default());
    let before = app.tab.doc.clone();
    app.clipboard_read(app.tab.file_epoch, app.tab.revision, Ok(outcome));

    assert!(app.status.contains(notice));
    assert_eq!(app.tab.selected.len(), 6);
    let pasted = app.tab.doc.clone();
    assert_eq!(pasted.atoms.len(), 7);
    assert_eq!(pasted.bonds.len(), 3);
    let first = pasted.atoms[1].position;
    for (atom, point) in pasted.atoms[1..].iter().zip(&original) {
        let expected = first.offset(point.x - original[0].x, point.y - original[0].y);
        assert!((atom.position.x - expected.x).abs() < 0.001);
        assert!((atom.position.y - expected.y).abs() < 0.001);
    }
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, pasted);
}

#[test]
fn a_wide_paste_lands_beside_the_drawing_and_a_small_one_near_the_view_centre() {
    let scheme = || {
        let mut part = Document::default();
        let a = part.add_atom("N", Point::new(-150., 0.));
        let b = part.add_atom("C", Point::new(150., 0.));
        part.add_bond(a, b, 1, "plain");
        part
    };
    let (mut app, _) = App::new();
    app.tab.doc = scheme();
    // As in a drawing that was edited: the amine shows its hydrogens.
    reshiki::atom_labels::refresh::refresh_edited(&Document::default(), &mut app.tab.doc);
    let before = app.tab.doc.clone();
    assert_eq!(before.atoms[0].label_h, 2);

    // Select all, copy, paste: a copy as wide as the drawing.
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome::native(scheme())),
    );
    assert_eq!(app.tab.selected.len(), 2);
    // The gap between the visible edges, labels included, is one bond length.
    let (_, original) = reshiki::scene::selection_bounds(&before, &before.all_ids()).unwrap();
    let (copy, _) = reshiki::scene::selection_bounds(&app.tab.doc, &app.tab.selected).unwrap();
    let gap = copy.x - original.x;
    assert!(
        (gap - before.drawing_style.bond_length_world).abs() < 1e-3,
        "The copy starts {gap} right of the original, not one bond length"
    );
    assert!(
        app.tab
            .selected
            .iter()
            .all(|id| app.tab.doc.atom(*id).unwrap().position.y == 0.),
        "and sits in the view's row"
    );
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before, "One Undo step");

    // A fragment keeps the small offset from the view's centre.
    let mut atom = Document::default();
    atom.add_atom("O", Point::default());
    let center = app.tab.camera.center;
    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome::native(atom)),
    );
    let pasted = app.tab.doc.atom(app.tab.selected[0]).unwrap().position;
    assert_eq!(pasted, center.offset(24., 24.));
}

#[test]
fn office_destination_uses_rich_copy_for_selection_or_drawing_without_mutating_either() {
    for selected in [false, true] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = Document::default();
        let a = app.tab.doc.add_atom("C", Point::default());
        app.tab.doc.add_atom("O", Point::new(200., 0.));
        app.tab.selected = if selected { vec![a] } else { vec![] };
        let drawing = app.tab.doc.clone();
        let selection = app.tab.selected.clone();
        let revision = app.tab.revision;
        if !selected {
            assert_eq!(app.copy_native(false, false, None).units(), 0);
            assert_eq!(app.status, "Select objects to copy");
        }
        let task = app.update(Message::CopyForOffice);
        assert!(
            task.units() > 0,
            "prepare only; do not publish to the actual clipboard"
        );
        assert!(app.native_copy_busy && app.tab.clipboard_busy);
        assert!(app.status.starts_with(if selected {
            "Preparing selection"
        } else {
            "Preparing full drawing"
        }));
        assert_eq!(app.tab.doc, drawing);
        assert_eq!(app.tab.selected, selection);
        assert_eq!(app.tab.revision, revision);
        assert!(!app.tab.history.can_undo());
        assert_eq!(
            app.copy_for_office().units(),
            0,
            "busy copies are serialized"
        );
    }
    let (mut app, _) = App::new();
    app.tab.doc = Document::default();
    assert_eq!(app.copy_for_office().units(), 0);
    assert_eq!(app.status, "There is nothing to copy");
    assert!(!app.native_copy_busy && !app.tab.clipboard_busy);
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn copy_shortcut_runs_the_office_action_while_export_is_visible() {
    use iced::keyboard::{Key, Modifiers};

    let key = Key::Character("c".into());
    let copy = || super::super::shortcuts::key_message(&key, &key, Modifiers::COMMAND).unwrap();
    for (tab, open, settings, uses_office_copy) in [
        (InspectorTab::Export, true, false, true),
        (InspectorTab::Export, false, false, false),
        (InspectorTab::Export, true, true, false),
        (InspectorTab::Properties, true, false, false),
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = Document::default();
        app.tab.doc.add_atom("O", Point::default());
        app.inspector_tab = tab;
        app.inspector_open = open;
        app.settings.open = settings;
        let original = app.tab.doc.clone();
        let task = app.update(copy());
        let prepares_copy = uses_office_copy && reshiki::clipboard::available();
        assert_eq!(app.native_copy_busy, prepares_copy);
        assert_eq!(app.tab.clipboard_busy, prepares_copy);
        if prepares_copy {
            assert!(task.units() > 0);
            assert!(app.status.starts_with("Preparing full drawing"));
        } else {
            assert_eq!(app.status, "Select objects to copy");
        }
        assert!(app.tab.selected.is_empty());
        assert_eq!(app.tab.doc, original);
        assert!(!app.tab.history.can_undo());
    }
}

#[test]
fn copy_scope_and_embedding_follow_the_open_panel_and_survive_changes_during_write() {
    if !reshiki::clipboard::available() {
        return;
    }
    for selected in [false, true] {
        for publication in [false, true] {
            for open in [false, true] {
                if publication && !open {
                    continue;
                }
                let (mut app, _) = App::new();
                app.tab.busy = false;
                let id = app.tab.doc.add_atom("N", Point::default());
                app.tab.doc.add_atom("O", Point::new(90., 0.));
                if selected {
                    app.tab.selected = vec![id];
                }
                app.inspector_tab = InspectorTab::Export;
                app.inspector_open = open;
                app.appearance.export_editable_drawing = true;
                app.export_tab_editable = Some(publication);
                let task = if publication {
                    app.update(Message::InspectorAction(
                        crate::app::inspector::Action::PublicationCopy,
                    ))
                } else {
                    app.copy_selection(false)
                };
                if !open && !selected {
                    assert_eq!(task.units(), 0);
                    assert_eq!(app.status, "Select objects to copy");
                    continue;
                }
                assert!(task.units() > 0);
                let scope = if selected {
                    "selection"
                } else {
                    "full drawing"
                };
                assert!(app.status.contains(scope));
                assert!(
                    app.status
                        .contains(if open { "pictures off" } else { "pictures on" })
                );
                assert_eq!(app.export_tab_editable, Some(publication));
                let mut receipt = success().unwrap();
                receipt.scope = scope;
                receipt.publication = publication;
                receipt.outcome.embedded = !open;
                app.tab.selected = if selected { vec![] } else { vec![id] };
                app.export_tab_editable = Some(open);
                app.clipboard_written(app.tab.file_epoch, app.tab.revision, vec![], Ok(receipt));
                assert!(app.status.contains(scope));
                assert!(app.status.contains(if open {
                    "Pictures omit"
                } else {
                    "Pictures include"
                }));
                assert_eq!(app.status.contains("Publication copy"), publication);
            }
        }
    }
}

#[test]
fn office_destination_payload_choice_does_not_change_regular_copy_options() {
    use crate::app::inspector::Action;
    let (mut app, _) = App::new();
    let defaults = app.copy_pictures(None);
    let _ = app.update(Message::InspectorAction(Action::ExportEditable(Some(
        false,
    ))));
    let _ = app.update(Message::InspectorAction(Action::ExportBackground(Some(
        crate::appearance::Background::Black,
    ))));
    let office = app.office_copy_pictures();
    assert!(!office.editable);
    assert_eq!(
        office.background,
        reshiki::export::Background::Color([0; 3])
    );
    assert_eq!(office.dpi, defaults.dpi);
    let ordinary = app.copy_pictures(None);
    assert_eq!(ordinary.background, defaults.background);
    assert_eq!(ordinary.editable, defaults.editable);
    assert_eq!(ordinary.dpi, defaults.dpi);
}

#[test]
fn a_wide_paste_keeps_the_zoom_and_scrolls_to_show_its_start() {
    let (mut app, _) = App::new();
    app.viewport = iced::Size::new(800., 600.);
    app.guides.rulers = true;
    app.tab.camera.zoom = 1.;
    app.tab.doc.add_atom("C", Point::default());
    app.tab.doc.add_atom("C", Point::new(1040., 0.));
    let before = app.tab.doc.clone();

    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome::native(before.clone())),
    );

    assert_eq!(app.tab.camera.zoom, 1.);
    let (lo, _) = reshiki::scene::selection_bounds(&app.tab.doc, &app.tab.selected).unwrap();
    let paper = app.guides.paper(iced::Rectangle::with_size(app.viewport));
    let x = app.tab.camera.screen(lo, paper).x;
    assert!((0.0..paper.width).contains(&x));
    assert!((x - paper.width / 2.).abs() < 1e-3, "its start is mid-view");
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn a_paste_that_is_on_screen_leaves_the_view_alone() {
    let (mut app, _) = App::new();
    app.viewport = iced::Size::new(800., 600.);
    app.tab.camera.center = Point::new(70., -40.);
    app.tab.camera.zoom = 1.5;
    app.tab.fit_to_view = true;
    let camera = app.tab.camera;
    let mut part = Document::default();
    part.add_atom("O", Point::default());

    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome::native(part)),
    );

    assert_eq!(app.tab.selected.len(), 1);
    assert_eq!(app.tab.camera.center, camera.center);
    assert_eq!(app.tab.camera.zoom, camera.zoom);
    assert!(app.tab.fit_to_view);
}

#[test]
fn a_clipped_picture_paste_that_fits_scrolls_both_corners_into_view() {
    let (mut app, _) = App::new();
    app.viewport = iced::Size::new(800., 600.);
    app.guides.rulers = true;
    app.tab.camera.zoom = 1.5;
    app.tab.fit_to_view = true;
    let camera = app.tab.camera;
    let paper = app.guides.paper(iced::Rectangle::with_size(app.viewport));
    let visible = iced::Rectangle::with_size(paper.size());
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    let picture = reshiki::pictures::Picture::import(bytes.get_ref()).unwrap();
    let mut part = picture.document();
    reshiki::pictures::resize(&mut part.graphics[0], 490., 368.).unwrap();

    app.clipboard_read(app.tab.file_epoch, app.tab.revision, Ok(part.into()));

    let (lo, hi) = reshiki::scene::selection_bounds(&app.tab.doc, &app.tab.selected).unwrap();
    let clipped = camera.screen(hi, paper);
    assert!(clipped.x > paper.width && clipped.y > paper.height);
    assert!(visible.contains(app.tab.camera.screen(lo, paper)));
    assert!(visible.contains(app.tab.camera.screen(hi, paper)));
    assert_eq!(app.tab.camera.zoom, camera.zoom);
    assert!(!app.tab.fit_to_view);
    assert_eq!(
        app.status,
        "Picture pasted · Drag the corner handles to resize"
    );
}

#[test]
fn a_paste_into_a_clipped_panel_scrolls_only_for_the_new_content() {
    use reshiki::graphics::{Graphic, GraphicKind};

    let (mut app, _) = App::new();
    app.viewport = iced::Size::new(800., 600.);
    app.tab.camera.zoom = 1.5;
    let camera = app.tab.camera;
    let panel_id = app.tab.doc.next_id();
    let mut panel = Graphic::dragged(
        panel_id,
        GraphicKind::Rectangle,
        Point::new(-470., -150.),
        Point::new(530., 150.),
        Default::default(),
        Default::default(),
        false,
    );
    panel.panel = Some(Default::default());
    app.tab.doc.graphics.push(panel);
    app.tab.selected = vec![panel_id];
    let mut part = Document::default();
    part.add_atom("O", Point::default());

    app.clipboard_read(
        app.tab.file_epoch,
        app.tab.revision,
        Ok(PasteOutcome::native(part)),
    );

    assert_eq!(app.tab.selected.len(), 2);
    assert!(app.tab.selected.contains(&panel_id));
    assert_eq!(app.tab.selected, app.tab.doc.groups[0].members);
    assert_eq!(app.tab.camera.center, camera.center);
    assert_eq!(app.tab.camera.zoom, camera.zoom);
}

#[test]
fn wave_zero_unstyled_paste_uses_the_target_canvas_ink() {
    use reshiki::{
        canvas_theme::CanvasTheme,
        palette::{Color, Palette},
    };
    let (mut app, _) = App::new();
    app.tab.doc.canvas_theme = CanvasTheme::Dark;
    let mut ethanol = Document::default();
    let a = ethanol.add_atom("C", Point::default());
    let b = ethanol.add_atom("C", Point::new(36., -21.));
    let c = ethanol.add_atom("O", Point::new(72., 0.));
    ethanol.add_bond(a, b, 1, "plain");
    ethanol.add_bond(b, c, 1, "plain");

    app.clipboard_read(app.tab.file_epoch, app.tab.revision, Ok(ethanol.into()));

    for bond in &app.tab.doc.bonds {
        assert_eq!(bond.color, Color::Ink);
        assert_eq!(Palette::of(&app.tab.doc).rgb(bond.color), [255; 3]);
    }
    let ink = reshiki::canvas_theme::atom_color(&app.tab.doc, &app.tab.doc.atoms[2]);
    assert_eq!(CanvasTheme::Dark.color(ink), [255; 3]);
}

#[tokio::test]
async fn copy_as_smarts_uses_selected_query_or_whole_drawing() {
    for selected in [true, false] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.tab.doc = reshiki::smarts::read("[#6;R](=[#8]).[N,O]").unwrap();
        if selected {
            app.tab.selected = app.tab.doc.atoms.iter().take(2).map(|a| a.id).collect();
        }
        let (key, copy) = prepared_text(app.copy_as(CopyFormat::Smarts)).await;
        assert_eq!(key.format, CopyFormat::Smarts);
        assert_eq!(
            copy.text(),
            Some(if selected {
                "[#6;R]=[#8]"
            } else {
                "[#6;R]=[#8].[N,O]"
            })
        );
    }
}
