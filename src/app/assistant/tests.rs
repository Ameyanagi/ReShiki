use super::*;

#[test]
fn equipment_drafts_keep_assistant_replies_and_defer_automatic_apply() {
    use crate::app::equipment_authoring;
    use reshiki::{
        document::Point,
        graphics::{Graphic, GraphicKind, GraphicStyle},
        palette::Color,
    };

    for automatic in [false, true] {
        for accept in [false, true] {
            for replacement in [false, true] {
                let (mut app, _) = App::new();
                app.tab.busy = false;
                let id = app.tab.doc.next_id();
                app.tab.doc.graphics.push(Graphic::dragged(
                    id,
                    GraphicKind::Rectangle,
                    Point::default(),
                    Point::new(40., 50.),
                    GraphicStyle {
                        fill: Some(Color::Paper),
                        ..Default::default()
                    },
                    Default::default(),
                    false,
                ));
                app.tab.selected = vec![id];
                app.assistant.tab = Some(app.tab.id);
                app.assistant.busy = true;
                app.assistant.preferences.auto_apply = automatic;
                let (sender, receiver) = tokio::sync::mpsc::channel(1);
                app.assistant.progress = Some(receiver);
                let before = app.tab.doc.clone();
                let revision = app.tab.revision;
                let _ = app.update(Message::EquipmentAuthoring(
                    equipment_authoring::Action::Begin,
                ));
                assert!(app.tab.equipment_authoring.is_some());
                for action in [
                    equipment_authoring::Action::Point(Point::default()),
                    equipment_authoring::Action::Point(Point::new(40., 0.)),
                    equipment_authoring::Action::Length("20".into()),
                    equipment_authoring::Action::Calibrate,
                ] {
                    let _ = app.update(Message::EquipmentAuthoring(action));
                }
                sender
                    .try_send(assistant::codex::Progress::Plan("Kept progress".into()))
                    .unwrap();
                let selected = app.tab.selected.clone();
                let equipment_preview = app.display_document().clone();
                let _ = app.update(Message::Assistant(Action::Poll));
                assert_eq!(app.assistant.plan, "Kept progress");
                let mut fragment = Document::default();
                fragment.add_atom("O", Point::new(200., 0.));
                let _ = app.update(Message::Assistant(Action::Done {
                    serial: app.assistant.serial,
                    epoch: app.tab.file_epoch,
                    revision,
                    replace: if replacement { vec![id] } else { vec![] },
                    result: Box::new(Ok(assistant::review::Outcome {
                        proposal: Proposal {
                            explanation: "Kept reply".into(),
                            ..Default::default()
                        },
                        document: fragment,
                        review: assistant::review::Report {
                            verified: true,
                            ..Default::default()
                        },
                    })),
                }));
                assert!(!app.assistant.busy);
                assert!(
                    app.assistant
                        .messages
                        .iter()
                        .any(|m| m.text == "Kept reply")
                );
                assert!(app.assistant.draft.is_some());
                assert_eq!(app.assistant.waiting_for_canvas_edit, automatic);
                let _ = app.update(Message::Assistant(Action::Poll));
                let _ = app.update(Message::Assistant(Action::Apply));
                assert_eq!(app.tab.doc, before);
                assert_eq!(app.tab.revision, revision);
                assert_eq!(app.tab.selected, selected);
                assert_eq!(app.display_document(), &equipment_preview);
                assert!(!app.tab.history.can_undo());
                assert!(app.tab.equipment_authoring.is_some());

                let _ = app.update(Message::EquipmentAuthoring(if accept {
                    equipment_authoring::Action::Accept
                } else {
                    equipment_authoring::Action::Discard
                }));
                assert!(app.tab.equipment_authoring.is_none(), "{}", app.status);
                let after_draft = app.tab.doc.clone();
                let _ = app.update(Message::Assistant(if automatic {
                    Action::Poll
                } else {
                    Action::Apply
                }));
                if accept && replacement {
                    assert!(
                        app.assistant.draft.is_some(),
                        "replacement needs review after Accept"
                    );
                    assert_eq!(app.tab.doc, after_draft);
                    continue;
                }
                assert!(app.assistant.draft.is_none());
                assert!(!app.assistant.waiting_for_canvas_edit);
                assert_eq!(app.tab.doc.atoms.len(), 1);
                let _ = app.update(Message::Undo);
                assert_eq!(app.tab.doc, after_draft, "Assistant Apply has its own Undo");
                if accept {
                    let _ = app.update(Message::Undo);
                    assert_eq!(app.tab.doc, before, "Equipment Accept has its own Undo");
                }
            }
        }
    }
}

#[test]
fn background_equipment_draft_keeps_its_assistant_result_without_touching_front() {
    use crate::app::equipment_authoring;
    use reshiki::{
        document::Point,
        graphics::{Graphic, GraphicKind, GraphicStyle},
        palette::Color,
    };
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let id = app.tab.doc.next_id();
    app.tab.doc.graphics.push(Graphic::dragged(
        id,
        GraphicKind::Rectangle,
        Point::default(),
        Point::new(40., 50.),
        GraphicStyle {
            fill: Some(Color::Paper),
            ..Default::default()
        },
        Default::default(),
        false,
    ));
    app.tab.selected = vec![id];
    let owner = app.tab.id;
    app.assistant.tab = Some(owner);
    app.assistant.busy = true;
    app.assistant.preferences.auto_apply = true;
    let before = app.tab.doc.clone();
    let _ = app.update(Message::EquipmentAuthoring(
        equipment_authoring::Action::Begin,
    ));
    assert!(app.tab.equipment_authoring.is_some());
    let (epoch, revision) = (app.tab.file_epoch, app.tab.revision);
    let front = super::super::tabs::tests::Front::new(&mut app);
    let mut fragment = Document::default();
    fragment.add_atom("O", Point::default());
    let _ = app.update(Message::Tab(
        owner,
        Box::new(Message::Assistant(Action::Done {
            serial: app.assistant.serial,
            epoch,
            revision,
            replace: vec![],
            result: Box::new(Ok(assistant::review::Outcome {
                proposal: Proposal::default(),
                document: fragment,
                review: assistant::review::Report {
                    verified: true,
                    ..Default::default()
                },
            })),
        })),
    ));
    let _ = app.update(Message::Assistant(Action::Poll));
    front.assert_unchanged(&app);
    assert!(!app.assistant.busy);
    assert!(app.assistant.draft.is_some());
    assert!(app.assistant.waiting_for_canvas_edit);
    let owner = app
        .tabs
        .background
        .iter()
        .find(|tab| tab.id == owner)
        .unwrap();
    assert!(owner.equipment_authoring.is_some());
    assert_eq!(owner.doc, before);
    assert_eq!(owner.revision, revision);
    assert!(!owner.history.can_undo());
}

#[test]
fn unsent_assistant_input_blocks_restart_until_cleared() {
    let mut state = State::default();
    assert!(!state.has_unfinished_work());
    state.input = text_editor::Content::with_text("Draw ferrocene");
    assert!(state.has_unfinished_work());
    state.input = text_editor::Content::new();
    state.source_image = Some(source_picture());
    assert!(state.has_unfinished_work());
    state.source_image = None;
    state.reading_image = true;
    assert!(state.has_unfinished_work());
    state.reading_image = false;
    assert!(!state.has_unfinished_work());
}

#[test]
fn sent_images_survive_composer_changes_stop_and_long_conversations() -> Result<(), String> {
    let (mut app, _) = App::new();
    let source = source_picture();
    app.assistant.source_image = Some(source.clone());
    let _ = app.assistant_action(Action::Send);
    assert_eq!(
        app.assistant
            .messages
            .first()
            .ok_or("Missing message")?
            .image,
        Some(source.clone())
    );
    let _ = app.assistant_action(Action::Stop);
    let _ = app.assistant_action(Action::ClearImage);
    for n in 0..30 {
        app.assistant.record("You", format!("Follow-up {n}"));
    }
    assert_eq!(
        app.assistant
            .messages
            .first()
            .ok_or("Missing message")?
            .image,
        Some(source.clone())
    );
    assert!(
        app.assistant
            .messages
            .last()
            .ok_or("Missing message")?
            .image
            .is_none()
    );
    assert_eq!(app.assistant.conversation().len(), 24);
    app.assistant.chat_offset = 120.;
    app.assistant.follow_chat = false;
    let task = app.assistant_action(Action::ViewImage(Some(source.clone())));
    assert_eq!(task.units(), 0);
    assert_eq!(app.assistant.viewed_image, Some(source));
    let _ = app.assistant_action(Action::ViewImage(None));
    assert_eq!(app.assistant.chat_offset, 120.);
    let _ = app.assistant_action(Action::Reset);
    assert!(app.assistant.messages.is_empty());
    assert!(app.assistant.viewed_image.is_none());
    Ok(())
}

fn source_picture() -> reshiki::pictures::Picture {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 255, 255, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).unwrap();
    reshiki::pictures::Picture::import(&png.into_inner()).unwrap()
}

#[test]
fn retry_resends_the_failed_send_text_and_image_and_clears_its_draft() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let image = source_picture();
    app.assistant.input = text_editor::Content::with_text("Redraw this esterification");
    app.assistant.source_image = Some(image.clone());
    let _ = app.assistant_action(Action::Send);
    let mut preview = Document::default();
    preview.add_atom("O", reshiki::document::Point::default());
    app.assistant.preview = Some(preview.clone());
    app.assistant.pending_proposal = Some(Proposal {
        explanation: "Failed draft".into(),
        ..Default::default()
    });
    let _ = app.assistant_action(Action::Done {
        serial: app.assistant.serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![],
        result: Box::new(Err("The model's reply couldn't be read.".into())),
    });
    assert!(app.assistant.retry);
    assert_eq!(app.assistant.draft.as_ref().unwrap().fragment, preview);
    app.assistant.input = text_editor::Content::with_text("Unsent follow-up");
    app.assistant.source_image = None;
    app.assistant.busy = true;
    assert_eq!(app.assistant_action(Action::Retry).units(), 0);
    assert_eq!(app.assistant.input.text(), "Unsent follow-up");
    assert!(app.assistant.source_image.is_none() && app.assistant.draft.is_some());
    app.assistant.busy = false;
    app.assistant.reading_image = true;
    assert_eq!(app.assistant_action(Action::Retry).units(), 0);
    assert!(app.assistant.draft.is_some());
    app.assistant.reading_image = false;
    assert!(app.assistant_action(Action::Retry).units() > 0);
    assert!(app.assistant.busy && !app.assistant.retry);
    let message = app.assistant.messages.last().unwrap();
    assert_eq!(message.text, "Redraw this esterification");
    assert_eq!(message.image, Some(image.clone()));
    assert_eq!(app.assistant.source_image, Some(image));
    assert!(app.assistant.draft.is_none() && app.assistant.pending_proposal.is_none());
    assert!(app.assistant.input.text().is_empty());
}

#[test]
fn failed_layout_improvements_do_not_offer_retry() {
    let (mut app, _) = App::new();
    app.tab
        .doc
        .add_atom("O", reshiki::document::Point::default());
    let _ = app.assistant_action(Action::Improve);
    assert!(
        app.assistant
            .messages
            .last()
            .unwrap()
            .text
            .starts_with("Improve layout: ")
    );
    let _ = app.assistant_action(Action::Done {
        serial: app.assistant.serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![],
        result: Box::new(Err("The model's reply couldn't be read.".into())),
    });
    assert!(!app.assistant.retry);
    assert_eq!(app.assistant_action(Action::Retry).units(), 0);
}

#[test]
fn attached_image_can_be_viewed_from_the_attachments_menu() {
    let (mut app, _) = App::new();
    let picture = source_picture();
    app.assistant.source_image = Some(picture.clone());
    let _ = app.assistant_action(Action::Menu(Some(Menu::Attachments)));
    let _ = app.assistant_action(Action::ViewImage(app.assistant.source_image.clone()));
    assert_eq!(app.assistant.viewed_image, Some(picture));
    assert!(app.assistant.menu.is_none());
    let _ = app.assistant_action(Action::ViewImage(None));
    assert!(app.assistant.viewed_image.is_none());
    assert!(app.assistant.source_image.is_some());
}

#[test]
fn preparation_passes_name_revisions_and_hide_restarted_structure_counts() {
    for (pass, preparing, assembled) in [
        (codex::Pass::Preview, "Revising the draft…", "Draft revised"),
        (
            codex::Pass::Final,
            "Preparing the final draft…",
            "Final draft assembled",
        ),
    ] {
        let (mut app, _) = App::new();
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        app.assistant.progress = Some(rx);
        tx.try_send(codex::Progress::Pass(pass)).unwrap();
        let _ = app.assistant_action(Action::Poll);
        assert_eq!(app.assistant.status, "Preparing structures…");
        assert_eq!(app.assistant.preparation, None);
        for completed in 1..=4 {
            tx.try_send(codex::Progress::Structures {
                completed,
                total: 4,
            })
            .unwrap();
            let _ = app.assistant_action(Action::Poll);
            assert_eq!(app.assistant.structures, Some((completed, 4)));
            assert_eq!(app.assistant.status, "Preparing structures…");
            if completed == 2 {
                // A panel preview does not start a new preparation pass.
                tx.try_send(codex::Progress::Preview(Box::default()))
                    .unwrap();
                let _ = app.assistant_action(Action::Poll);
                assert_eq!(app.assistant.status, "Layout assembled");
                assert_eq!(app.assistant.preparation, None);
            }
        }
        tx.try_send(codex::Progress::Preview(Box::default()))
            .unwrap();
        let _ = app.assistant_action(Action::Poll);
        assert_eq!(app.assistant.status, "Layout assembled");
        assert_eq!(app.assistant.structures, Some((4, 4)));

        tx.try_send(codex::Progress::Pass(pass)).unwrap();
        let _ = app.assistant_action(Action::Poll);
        assert_eq!(app.assistant.status, preparing);
        assert!(app.assistant.structures.is_none());
        tx.try_send(codex::Progress::Structures {
            completed: 1,
            total: 4,
        })
        .unwrap();
        let _ = app.assistant_action(Action::Poll);
        assert_eq!(app.assistant.status, preparing);
        assert!(app.assistant.structures.is_none());
        tx.try_send(codex::Progress::Preview(Box::default()))
            .unwrap();
        let _ = app.assistant_action(Action::Poll);
        assert_eq!(app.assistant.status, assembled);
        assert!(app.assistant.structures.is_none());

        // Another panel preview belongs to the same pass.
        tx.try_send(codex::Progress::Structures {
            completed: 2,
            total: 4,
        })
        .unwrap();
        let _ = app.assistant_action(Action::Poll);
        assert_eq!(app.assistant.status, preparing);
        assert_eq!(app.assistant.preparation, Some(pass));
        assert!(app.assistant.structures.is_none());
        tx.try_send(codex::Progress::Preview(Box::default()))
            .unwrap();
        let _ = app.assistant_action(Action::Poll);
        assert_eq!(app.assistant.status, assembled);

        let _ = app.assistant_action(Action::SetPrompt("Draw water".into()));
        let _ = app.assistant_action(Action::Send);
        assert_eq!(app.assistant.preparation, None);
        assert!(app.assistant.structures.is_none());
    }
}

#[test]
fn pasting_image_attaches_until_send_without_mutating_the_canvas() {
    let (mut app, _) = App::new();
    let before = app.tab.doc.clone();
    let picture = source_picture();
    let task = app.assistant_action(Action::ImageRead {
        serial: app.assistant.image_serial,
        epoch: app.tab.file_epoch,
        image_only: false,
        result: Ok(Some(picture.clone())),
    });
    assert_eq!(task.units(), 0);
    assert!(!app.assistant.busy);
    assert_eq!(app.assistant.source_image, Some(picture));
    assert_eq!(app.tab.doc, before);
    assert!(app.assistant.messages.is_empty());
    let task = app.assistant_action(Action::Send);
    assert!(task.units() > 0);
    assert!(app.assistant.busy);
    assert!(
        app.assistant
            .messages
            .last()
            .unwrap()
            .text
            .contains("attached image")
    );
    let _ = app.assistant_action(Action::Stop);
    assert!(!app.assistant.busy);
}

#[test]
fn late_clipboard_results_cannot_restart_reset_or_stopped_work() {
    let (mut app, _) = App::new();
    let serial = app.assistant.image_serial;
    let epoch = app.tab.file_epoch;
    let _ = app.assistant_action(Action::Reset);
    let _ = app.assistant_action(Action::ImageRead {
        serial,
        epoch,
        image_only: false,
        result: Ok(Some(source_picture())),
    });
    let _ = app.assistant_action(Action::TextPasted {
        serial,
        epoch,
        text: Some("stale text".into()),
    });
    assert!(app.assistant.source_image.is_none());
    assert!(app.assistant.input.text().trim().is_empty());
    assert!(!app.assistant.busy);
    let serial = app.assistant.image_serial;
    let _ = app.assistant_action(Action::Stop);
    let _ = app.assistant_action(Action::ImageRead {
        serial,
        epoch,
        image_only: false,
        result: Ok(Some(source_picture())),
    });
    assert!(app.assistant.source_image.is_none());
    assert!(!app.assistant.busy);
}

#[test]
fn text_paste_and_stale_document_image_keep_the_canvas_unchanged() {
    let (mut app, _) = App::new();
    let before = app.tab.doc.clone();
    let serial = app.assistant.image_serial;
    let epoch = app.tab.file_epoch;
    let _ = app.assistant_action(Action::TextPasted {
        serial,
        epoch,
        text: Some("Draw ethanol".into()),
    });
    assert_eq!(app.assistant.input.text().trim(), "Draw ethanol");
    let _ = app.assistant_action(Action::ImageRead {
        serial,
        epoch: epoch.wrapping_add(1),
        image_only: false,
        result: Ok(Some(source_picture())),
    });
    assert!(app.assistant.source_image.is_none());
    assert!(!app.assistant.busy);
    assert_eq!(app.tab.doc, before);
}
#[test]
fn menus_and_completion_preserve_history_scroll_until_jump_is_requested() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.assistant_action(Action::ChatScrolled {
        follow: false,
        offset: 240.,
    });
    for menu in [Menu::Models, Menu::Effort, Menu::Attachments] {
        let task = app.assistant_action(Action::Menu(Some(menu)));
        assert_eq!(task.units(), 0);
        assert!(!app.assistant.follow_chat);
        assert_eq!(app.assistant.chat_offset, 240.);
        let _ = app.assistant_action(Action::Menu(None));
    }
    ready(&mut app);
    assert!(!app.assistant.follow_chat);
    assert_eq!(app.assistant.chat_offset, 240.);
    assert!(app.assistant.draft.is_some());
    let task = app.assistant_action(Action::JumpToResult);
    assert!(task.units() > 0);
    assert!(app.assistant.follow_chat);
    let _ = app.assistant_action(Action::Reset);
    assert_eq!(app.assistant.chat_offset, 0.);
}

#[test]
fn a_new_selection_returns_to_properties_but_styling_keeps_the_assistant() {
    use crate::canvas::Edit;
    use reshiki::{
        arrows::{ArrowStyle, Preset},
        document::{Annotation, Arrow, Point},
        graphics::{Graphic, GraphicKind, GraphicStyle},
        typography::StyleChange,
    };
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let carbon = app.tab.doc.add_atom("C", Point::default());
    let oxygen = app.tab.doc.add_atom("O", Point::new(42., 0.));
    app.tab.doc.add_bond(carbon, oxygen, 1, "plain");
    let caption = app.tab.doc.next_id();
    app.tab.doc.annotations.push(Annotation {
        background: None,
        angle: 0.,
        id: caption,
        position: Point::new(80., -30.),
        text: "Reaction conditions".into(),
        format: Default::default(),
    });
    let arrow = app.tab.doc.next_id();
    app.tab.doc.arrows.push(Arrow::new(
        arrow,
        Point::new(70., 0.),
        Point::new(140., 0.),
        Preset::Forward,
        ArrowStyle::default(),
    ));
    let graphic = app.tab.doc.next_id();
    app.tab.doc.graphics.push(Graphic::dragged(
        graphic,
        GraphicKind::Rectangle,
        Point::new(-30., -50.),
        Point::new(170., 50.),
        GraphicStyle::default(),
        Default::default(),
        false,
    ));
    app.assistant.account = Some(codex::Account {
        connected: true,
        models: vec![],
    });
    let _ = app.assistant_action(Action::Open);
    let _ = app.assistant_action(Action::AutoApply(true));
    let _ = app.assistant_action(Action::Replace(true));
    let _ = app.assistant_action(Action::SetPrompt("Replace this scheme".into()));
    let original = app.tab.doc.clone();
    let revision = app.tab.revision;
    let _ = app.update(Message::SelectAll);
    assert_eq!(app.tab.selected, original.all_ids());
    assert_eq!(app.inspector_tab, InspectorTab::Properties);
    for ids in [
        vec![carbon, oxygen],
        vec![caption],
        vec![arrow],
        vec![graphic],
        vec![],
    ] {
        let _ = app.update(Message::Assistant(Action::Open));
        let _ = app.update(Message::Canvas(Edit::Select(ids.clone())));
        assert_eq!(app.tab.selected, ids);
        assert!(app.inspector_open);
        assert_eq!(app.inspector_tab, InspectorTab::Properties);
        assert_eq!(app.tab.doc, original);
        assert_eq!(app.tab.revision, revision);
        assert!(!app.tab.history.can_undo());
        assert!(app.assistant.preferences.auto_apply && app.assistant.replace);
        assert_eq!(app.assistant.input.text(), "Replace this scheme");
    }
    let _ = app.update(Message::SelectAll);
    let _ = app.update(Message::Assistant(Action::Open));
    let _ = app.update(Message::TextStyle(StyleChange::Color(
        reshiki::palette::Color::Custom([32, 80, 145]),
    )));
    let colored = app.tab.doc.clone();
    assert_ne!(colored, original);
    assert_eq!(app.inspector_tab, InspectorTab::Assistant);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
    assert_eq!(app.inspector_tab, InspectorTab::Assistant);
    assert!(!app.tab.history.can_undo());
    let _ = app.update(Message::Redo);
    assert_eq!(app.tab.doc, colored);
    assert_eq!(app.inspector_tab, InspectorTab::Assistant);
    // Explicit navigation still opens the ordinary selection controls.
    let _ = app.update(Message::Inspector(InspectorTab::Properties));
    let _ = app.update(Message::Canvas(Edit::Select(vec![caption])));
    assert_eq!(app.inspector_tab, InspectorTab::Properties);
    assert_eq!(app.tab.caption_target, Some(caption));
}

#[test]
fn automatic_canvas_edits_wait_for_a_text_draft_and_keep_separate_undo_steps() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.assistant.preferences.auto_apply = true;
    let _ = app.inline_action(super::super::inline_text::Action::Begin(
        None,
        reshiki::document::Point::default(),
    ));
    app.caption_action(text_editor::Action::Edit(text_editor::Edit::Paste(
        String::from("Current label").into(),
    )));
    ready(&mut app);
    assert!(app.tab.doc.atoms.is_empty());
    assert!(app.assistant.waiting_for_canvas_edit);
    assert_eq!(app.tab.caption, "Current label");
    assert!(app.finish_inline(true));
    let text_document = app.tab.doc.clone();
    let _ = app.assistant_action(Action::Poll);
    assert_eq!(app.tab.doc.atoms.len(), 1);
    assert_eq!(app.tab.doc.annotations, text_document.annotations);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, text_document);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, Document::default());
}

#[test]
fn requests_poll_and_apply_in_their_original_tab() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.assistant.input = text_editor::Content::with_text("Draw water");
    app.assistant.preferences.auto_apply = true;
    let id = app.tab.id;
    let _ = app.update(Message::Assistant(Action::Send));
    assert_eq!(app.assistant.tab, Some(id));
    let canvas = app.assistant.canvas.as_ref().unwrap().clone();
    let (epoch, revision) = (app.tab.file_epoch, app.tab.revision);
    let front = super::super::tabs::tests::Front::new(&mut app);
    let _ = app.update(Message::Assistant(Action::Poll));
    let snapshot = canvas.read().unwrap();
    assert_eq!(snapshot.epoch, epoch);
    assert!(snapshot.document.all_ids().is_empty());
    drop(snapshot);
    let mut fragment = Document::default();
    fragment.add_atom("O", reshiki::document::Point::default());
    let _ = app.update(Message::Tab(
        id,
        Box::new(Message::Assistant(Action::Done {
            serial: app.assistant.serial,
            epoch,
            revision,
            replace: vec![],
            result: Box::new(Ok(assistant::review::Outcome {
                proposal: Proposal::default(),
                document: fragment,
                review: assistant::review::Report {
                    verified: true,
                    ..Default::default()
                },
            })),
        })),
    ));
    front.assert_unchanged(&app);
    assert!(!app.assistant.busy && app.assistant.draft.is_none());
    assert_eq!(app.tabs.background[0].doc.atoms[0].element, "O");
    assert!(app.tabs.background[0].history.can_undo());
}

#[test]
fn closing_the_request_tab_cancels_its_canvas_and_ignores_late_results() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.assistant.input = text_editor::Content::with_text("Draw water");
    let id = app.tab.id;
    let _ = app.update(Message::Assistant(Action::Send));
    let serial = app.assistant.serial;
    let _ = app.close_active_tab();
    assert!(app.assistant.tab.is_none() && app.assistant.canvas.is_none());
    assert!(!app.assistant.busy);
    let front = super::super::tabs::tests::Front::new(&mut app);
    let _ = app.update(Message::Tab(
        id,
        Box::new(Message::Assistant(Action::Done {
            serial,
            epoch: 0,
            revision: 0,
            replace: vec![],
            result: Box::new(Err("Late failure".into())),
        })),
    ));
    front.assert_unchanged(&app);
    assert!(!app.assistant.error && app.assistant.draft.is_none());
}
fn ready(app: &mut App) {
    let mut fragment = Document::default();
    fragment.add_atom("O", reshiki::document::Point::default());
    let proposal = Proposal {
        sketch: None,
        replace_ids: vec![],
        composition: Default::default(),
        explanation: "Water".into(),
        molecules: vec![assistant::Molecule {
            smiles: "O".into(),
            label: "".into(),
            coefficient: 1,
            rotation: 0.,
            compact: false,
        }],
        reactions: vec![],
    };
    let _ = app.assistant_action(Action::Done {
        serial: app.assistant.serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![],
        result: Box::new(Ok(assistant::review::Outcome {
            proposal,
            document: fragment,
            review: assistant::review::Report {
                verified: true,
                ..Default::default()
            },
        })),
    });
}
#[test]
fn proposal_apply_is_one_undo_and_reject_is_nonmutating() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab
        .doc
        .add_atom("C", reshiki::document::Point::default());
    let before = app.tab.doc.clone();
    ready(&mut app);
    assert_eq!(app.tab.doc, before);
    let _ = app.assistant_action(Action::Reject);
    assert_eq!(app.tab.doc, before);
    assert!(!app.tab.history.undo(&mut app.tab.doc));
    ready(&mut app);
    let _ = app.assistant_action(Action::Apply);
    assert_eq!(app.tab.doc.atoms.len(), 2);
    assert!(app.tab.history.undo(&mut app.tab.doc));
    assert_eq!(app.tab.doc, before);
    assert!(app.tab.history.redo(&mut app.tab.doc));
    assert_eq!(app.tab.doc.atoms.len(), 2);
}
#[test]
fn edits_new_documents_and_cancelled_requests_cannot_be_overwritten() {
    let (mut app, _) = App::new();
    ready(&mut app);
    let before = app.tab.doc.clone();
    app.tab
        .doc
        .add_atom("N", reshiki::document::Point::default());
    app.changed(before);
    let edited = app.tab.doc.clone();
    if let Some(draft) = &mut app.assistant.draft {
        draft.replace = edited.all_ids();
    }
    let _ = app.assistant_action(Action::Apply);
    assert_eq!(app.tab.doc, edited);
    assert!(app.assistant.draft.is_some());
    ready(&mut app);
    app.tab.file_epoch += 1;
    let _ = app.assistant_action(Action::Apply);
    assert_eq!(app.tab.doc, edited);
    let serial = app.assistant.serial;
    let _ = app.assistant_action(Action::Reset);
    let _ = app.assistant_action(Action::Done {
        serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![],
        result: Box::new(Err("late".into())),
    });
    assert!(app.assistant.draft.is_none());
    assert!(app.assistant.status.is_empty());
}
#[test]
fn async_progress_does_not_block_editing_and_additive_proposals_rebase_safely() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.assistant_action(Action::SetPrompt("Draw water".into()));
    let _ = app.assistant_action(Action::Send);
    assert!(app.assistant.busy);
    let serial = app.assistant.serial;
    let before = app.tab.doc.clone();
    let atom = app
        .tab
        .doc
        .add_atom("N", reshiki::document::Point::new(120., 120.));
    app.changed(before);
    let edited = app.tab.doc.clone();
    let _ = app.assistant_action(Action::SetPrompt("Next request while waiting".into()));
    assert!(app.assistant.busy);
    assert_eq!(app.assistant.input.text(), "Next request while waiting");
    let _ = app.assistant_action(Action::Stop);
    assert!(!app.assistant.busy);
    let _ = app.assistant_action(Action::Done {
        serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![],
        result: Box::new(Err("late response".into())),
    });
    assert_eq!(app.tab.doc, edited);
    ready(&mut app);
    app.tab.revision += 1;
    let _ = app.assistant_action(Action::Apply);
    assert_eq!(app.tab.doc.atom(atom), edited.atom(atom));
    assert_eq!(app.tab.doc.atoms.len(), edited.atoms.len() + 1);
    assert!(app.tab.history.undo(&mut app.tab.doc));
    assert_eq!(app.tab.doc, edited);
}
#[test]
fn accept_all_applies_valid_proposals_as_one_undo_and_respects_changed_selection() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let original = app.tab.doc.clone();
    let _ = app.assistant_action(Action::AutoApply(true));
    ready(&mut app);
    assert!(app.assistant.draft.is_none());
    assert_eq!(app.tab.doc.atoms.len(), original.atoms.len() + 1);
    assert!(app.tab.history.undo(&mut app.tab.doc));
    assert_eq!(app.tab.doc, original);
    assert!(app.tab.history.redo(&mut app.tab.doc));
    let _ = app.assistant_action(Action::AutoApply(false));
    let before = app.tab.doc.clone();
    ready(&mut app);
    assert_eq!(app.tab.doc, before);
    if let Some(draft) = &mut app.assistant.draft {
        draft.replace = before.all_ids();
        draft.revision = app.tab.revision.wrapping_sub(1);
    }
    let _ = app.assistant_action(Action::AutoApply(true));
    assert_eq!(app.tab.doc, before);
    assert!(app.assistant.draft.is_some());
    assert!(app.assistant.error);
}
#[test]
fn assistant_stop_before_preview_reports_nothing_added() {
    let (mut app, _) = App::new();
    let original = app.tab.doc.clone();
    app.assistant.busy = true;
    app.assistant_stop();
    assert!(!app.assistant.busy);
    assert_eq!(app.assistant.status, "Stopped");
    assert_eq!(
        app.assistant.messages.last().unwrap().text,
        "Stopped before a preview was ready. Nothing was added to the drawing."
    );
    assert!(app.assistant.draft.is_none());
    assert_eq!(app.tab.doc, original);
}

#[test]
fn assistant_stop_with_preview_retains_draft() {
    let (mut app, _) = App::new();
    let original = app.tab.doc.clone();
    app.assistant.busy = true;
    let mut preview = Document::default();
    preview.add_atom("O", reshiki::document::Point::default());
    app.assistant.preview = Some(preview.clone());
    app.assistant.pending_scope = Some((app.tab.file_epoch, app.tab.revision, vec![]));
    app.assistant_stop();
    assert!(!app.assistant.busy);
    assert_eq!(
        app.assistant.status,
        "Stopped · Completed previews are retained"
    );
    assert_eq!(
        app.assistant.messages.last().unwrap().text,
        "Stopped. Completed previews remain available below."
    );
    assert_eq!(app.assistant.draft.as_ref().unwrap().fragment, preview);
    assert_eq!(app.tab.doc, original);
}

#[test]
fn immediate_activity_stop_retains_preview_and_unverified_drafts_require_review() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let _ = app.assistant_action(Action::SetPrompt("Draw water".into()));
    let start = std::time::Instant::now();
    let _ = app.assistant_action(Action::Send);
    assert!(start.elapsed() < std::time::Duration::from_millis(200));
    assert!(app.assistant.busy && app.assistant.started.is_some());
    assert_eq!(app.assistant.status, "Preparing your scheme…");
    let original = app.tab.doc.clone();
    let mut preview = Document::default();
    preview.add_atom("O", reshiki::document::Point::default());
    app.assistant.preview = Some(preview.clone());
    let _ = app.assistant_action(Action::Stop);
    assert!(!app.assistant.busy);
    assert_eq!(app.assistant.draft.as_ref().unwrap().fragment, preview);
    let _ = app.assistant_action(Action::AutoApply(true));
    assert_eq!(app.tab.doc, original);
    assert!(app.assistant.draft.is_some());
    let _ = app.assistant_action(Action::PreviewEdit(assistant::review::Edit::Move {
        target: "molecule:0".into(),
        dx_pt: 6.,
        dy_pt: 0.,
    }));
    assert_ne!(
        app.assistant.draft.as_ref().unwrap().fragment.atoms[0].position,
        preview.atoms[0].position
    );
    assert_eq!(app.tab.doc, original);
}

// Baseline state fixtures for #93: written before setup production changes,
// then adapted to typed outcomes. Source/UI confirmation preceded implementation;
// fixture execution waited for the shared Cargo lane.
#[test]
fn first_use_connection_states_do_not_change_the_drawing() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab
        .doc
        .add_atom("O", reshiki::document::Point::default());
    let drawing = app.tab.doc.clone();
    let task = app.assistant_action(Action::Open);
    assert!(task.units() > 0);
    assert!(app.assistant.busy);
    assert_eq!(app.assistant.status, "Connecting to Codex…");
    assert_eq!(app.inspector_tab, InspectorTab::Assistant);
    let serial = app.assistant.serial;
    let _ = app.assistant_action(Action::Connected(
        serial,
        Ok(codex::Account {
            connected: false,
            models: vec![],
        }),
    ));
    assert!(!app.assistant.busy);
    assert!(app.assistant.error);
    assert!(app.assistant.status.contains("codex login"));
    assert_eq!(app.tab.doc, drawing);

    assert!(app.assistant_action(Action::Connect).units() > 0);
    let serial = app.assistant.serial;
    let _ = app.assistant_action(Action::Connected(
        serial,
        Err(codex::ConnectionError::ModelsFailed),
    ));
    assert!(!app.assistant.busy);
    assert!(app.assistant.error);
    assert_eq!(
        app.assistant.status,
        codex::ConnectionError::ModelsFailed.to_string()
    );
    assert_eq!(app.tab.doc, drawing);

    assert!(app.assistant_action(Action::Connect).units() > 0);
    let serial = app.assistant.serial;
    let _ = app.assistant_action(Action::Connected(
        serial,
        Ok(codex::Account {
            connected: true,
            models: vec![],
        }),
    ));
    assert!(!app.assistant.busy);
    assert!(!app.assistant.error);
    assert_eq!(app.assistant.status, "Connected to Codex");
    assert_eq!(app.tab.doc, drawing);
}

#[test]
fn cancelling_first_connection_ignores_late_result_and_permits_retry() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    let drawing = app.tab.doc.clone();
    let _ = app.assistant_action(Action::Connect);
    let serial = app.assistant.serial;
    let cancel = app.assistant.cancel.clone();
    let _ = app.assistant_action(Action::Stop);
    assert!(cancel.stopped());
    assert!(!app.assistant.busy);
    let status = app.assistant.status.clone();
    let _ = app.assistant_action(Action::Connected(
        serial,
        Ok(codex::Account {
            connected: true,
            models: vec![],
        }),
    ));
    assert!(app.assistant.account.is_none());
    assert_eq!(app.assistant.status, status);
    assert!(app.assistant_action(Action::Connect).units() > 0);
    assert!(!app.assistant.cancel.stopped());
    assert_eq!(app.tab.doc, drawing);
}

#[test]
fn failed_refresh_clears_old_account_and_each_setup_failure_allows_drawing_and_retry() {
    use super::setup::Connection;
    for failure in [
        codex::ConnectionError::MissingInstallation,
        codex::ConnectionError::InvalidExecutable,
        codex::ConnectionError::StartFailed,
        codex::ConnectionError::HandshakeFailed,
        codex::ConnectionError::AccountFailed,
        codex::ConnectionError::ModelsFailed,
        codex::ConnectionError::NoModels,
    ] {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        app.assistant.account = Some(codex::Account {
            connected: true,
            models: vec![],
        });
        let _ = app.assistant_action(Action::Connect);
        assert!(app.assistant.account.is_none());
        let serial = app.assistant.serial;
        let _ = app.assistant_action(Action::Connected(serial, Err(failure)));
        assert_eq!(app.assistant.connection, Connection::Failed(failure));
        assert!(app.assistant.account.is_none());
        app.assistant.input = text_editor::Content::with_text("Draw ethanol");
        assert_eq!(app.assistant_action(Action::Send).units(), 0);
        assert!(!app.assistant.busy);
        app.tool = crate::canvas::Tool::Atom;
        let _ = app.update(Message::Canvas(crate::canvas::Edit::Click(
            reshiki::document::Point::new(120., 120.),
        )));
        assert_eq!(app.tab.doc.atoms.len(), 1);
        assert!(app.assistant_action(Action::Connect).units() > 0);
        assert_eq!(app.assistant.connection, Connection::Checking);
        let _ = app.assistant_action(Action::Stop);
        assert_eq!(app.assistant.connection, Connection::Cancelled);
    }
}

/// S19: a proposal names the objects it replaces, and text in an opened
/// drawing can shape that choice. Accept all edits applies a replacement
/// only inside the user's selection; any other waits for Apply.
#[test]
fn accept_all_reviews_a_replacement_outside_the_selection() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.assistant.preferences.auto_apply = true;
    let kept = app
        .tab
        .doc
        .add_atom("N", reshiki::document::Point::default());
    let chosen = app
        .tab
        .doc
        .add_atom("S", reshiki::document::Point::new(200., 0.));
    let elements = |app: &App| -> Vec<String> {
        let mut elements: Vec<_> = app
            .tab
            .doc
            .atoms
            .iter()
            .map(|a| a.element.clone())
            .collect();
        elements.sort();
        elements
    };
    let done_in = |app: &mut App, replace_ids: Vec<u64>, replace: Vec<u64>| {
        let mut fragment = Document::default();
        fragment.add_atom("O", reshiki::document::Point::default());
        let _ = app.assistant_action(Action::Done {
            serial: app.assistant.serial,
            epoch: app.tab.file_epoch,
            revision: app.tab.revision,
            replace,
            result: Box::new(Ok(assistant::review::Outcome {
                proposal: Proposal {
                    replace_ids,
                    ..Default::default()
                },
                document: fragment,
                review: assistant::review::Report {
                    verified: true,
                    ..Default::default()
                },
            })),
        });
    };
    let done = |app: &mut App, replace_ids| done_in(app, replace_ids, vec![]);
    app.tab.selected = vec![chosen];
    done(&mut app, vec![kept]);
    assert!(app.assistant.draft.is_some());
    assert_eq!(elements(&app), ["N", "S"]);
    assert_eq!(
        app.assistant.status,
        "Ready for review · It replaces objects outside the selection"
    );
    // Choosing Accept all edits again does not apply it either.
    let _ = app.assistant_action(Action::AutoApply(true));
    assert!(app.assistant.draft.is_some());
    assert_eq!(elements(&app), ["N", "S"]);
    let _ = app.assistant_action(Action::Apply);
    assert!(app.assistant.draft.is_none());
    assert_eq!(elements(&app), ["O", "S"]);
    // A replacement inside the selection is applied at once.
    app.tab.selected = vec![chosen];
    done(&mut app, vec![chosen]);
    assert!(app.assistant.draft.is_none());
    assert_eq!(elements(&app), ["O", "O"]);
    // A proposal that names nothing replaces what was selected when the
    // request was sent. With the selection cleared since, that waits too.
    let sent: Vec<u64> = app.tab.doc.atoms.iter().map(|a| a.id).collect();
    app.tab.selected = vec![];
    done_in(&mut app, vec![], sent.clone());
    assert!(app.assistant.draft.is_some());
    assert_eq!(elements(&app), ["O", "O"]);
    assert_eq!(
        app.assistant.status,
        "Ready for review · It replaces objects outside the selection"
    );
    // With the selection kept, it is applied at once.
    app.tab.selected = sent.clone();
    done_in(&mut app, vec![], sent);
    assert!(app.assistant.draft.is_none());
    assert_eq!(elements(&app), ["O"]);
    // An Apply that waits for a text edit checks the selection again when
    // the edit ends: deselecting during the edit leaves the draft for review.
    let target = app.tab.doc.atoms[0].id;
    let _ = app.inline_action(super::super::inline_text::Action::Begin(
        None,
        reshiki::document::Point::new(400., 0.),
    ));
    app.tab.selected = vec![target];
    done(&mut app, vec![target]);
    assert!(app.assistant.waiting_for_canvas_edit);
    app.tab.selected = vec![];
    assert!(app.finish_inline(false));
    let _ = app.assistant_action(Action::Poll);
    assert!(!app.assistant.waiting_for_canvas_edit);
    assert!(app.assistant.draft.is_some());
    assert_eq!(elements(&app), ["O"]);
    assert_eq!(
        app.assistant.status,
        "Ready for review · It replaces objects outside the selection"
    );
    // Apply still applies it.
    let _ = app.assistant_action(Action::Apply);
    assert!(app.assistant.draft.is_none());
    // Choosing Accept all edits for a waiting draft during a text edit
    // checks the selection the same way when the edit ends.
    let _ = app.assistant_action(Action::AutoApply(false));
    let target = app.tab.doc.atoms[0].id;
    let _ = app.inline_action(super::super::inline_text::Action::Begin(
        None,
        reshiki::document::Point::new(400., 0.),
    ));
    app.tab.selected = vec![target];
    done(&mut app, vec![target]);
    assert!(!app.assistant.waiting_for_canvas_edit);
    let _ = app.assistant_action(Action::AutoApply(true));
    assert!(app.assistant.waiting_for_canvas_edit);
    app.tab.selected = vec![];
    assert!(app.finish_inline(false));
    let _ = app.assistant_action(Action::Poll);
    assert!(app.assistant.draft.is_some());
    assert_eq!(elements(&app), ["O"]);
    assert_eq!(
        app.assistant.status,
        "Ready for review · It replaces objects outside the selection"
    );
}

#[tokio::test]
#[ignore = "Opt-in renderer check for the retained Assistant draft"]
async fn failed_layout_improvement_keeps_the_retained_draft_action() {
    use crate::app::drawing_polish_qa::Ui;
    let (mut app, _) = App::new();
    let atom = app
        .tab
        .doc
        .add_atom("O", reshiki::document::Point::default());
    app.inspector_tab = InspectorTab::Assistant;
    let _ = app.assistant_action(Action::Improve);
    assert!(app.assistant.busy && app.assistant.preview.is_some());
    let _ = app.assistant_action(Action::Done {
        serial: app.assistant.serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![atom],
        result: Box::new(Err("The Codex request timed out.".into())),
    });
    let draft = app.assistant.draft.as_ref().expect("Retained draft");
    let fragment = draft.fragment.clone();
    assert!(app.assistant.error && !app.assistant.retry);

    let mut ui = Ui::new(iced::Size::new(1280., 820.), false).await;
    let controls = ui.semantics(&app);
    assert!(
        controls
            .nodes
            .iter()
            .any(|node| { node.id == "assistant-improve-draft" && node.enabled })
    );
    assert!(
        !controls
            .nodes
            .iter()
            .any(|node| node.id == "assistant-retry")
    );
    let revision = app.tab.revision;
    app.tab.revision += 1;
    assert!(
        ui.semantics(&app)
            .nodes
            .iter()
            .any(|node| { node.id == "assistant-improve-draft" && !node.enabled })
    );
    app.tab.revision = revision;
    ui.activate(&mut app, "assistant-improve-draft");
    assert!(app.assistant.busy);
    assert_eq!(app.assistant.preview.as_ref(), Some(&fragment));
}

#[tokio::test]
#[ignore = "Opt-in renderer check for the Assistant scroll controls"]
async fn failed_request_offers_a_jump_when_chat_is_scrolled_up() {
    use crate::app::drawing_polish_qa::Ui;

    let (mut app, _) = App::new();
    app.inspector_open = true;
    app.inspector_tab = InspectorTab::Assistant;
    app.assistant.connection = setup::Connection::Ready;
    for i in 1..=18 {
        app.assistant
            .record("You", format!("Read earlier message {i}."));
    }
    app.assistant.record("You", "Draw ethanol.".into());
    app.assistant.busy = true;
    let _ = app.assistant_action(Action::ChatScrolled {
        follow: false,
        offset: 0.,
    });
    let _ = app.assistant_action(Action::Done {
        serial: app.assistant.serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![],
        result: Box::new(Err(
            "The connection closed before a preview was ready.".into()
        )),
    });
    assert!(app.assistant.error && !app.assistant.busy && !app.assistant.follow_chat);
    assert!(app.assistant.draft.is_none() && app.assistant.completed.is_none());

    let mut ui = Ui::new(iced::Size::new(1280., 820.), false).await;
    if let Some(dir) = std::env::var_os("RESHIKI_ASSISTANT_ERROR_QA") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (mode, name) in [
            (crate::appearance::Mode::Light, "light"),
            (crate::appearance::Mode::Dark, "dark"),
        ] {
            app.appearance.mode = mode;
            ui.capture(
                &app,
                Some(&dir.join(format!("assistant-jump-to-error-{name}.png"))),
            );
        }
    }
    let controls = ui.semantics(&app);
    let jump = controls
        .nodes
        .iter()
        .find(|node| node.id == "assistant-jump-to-latest")
        .expect("A failed request offers Jump to error while reading earlier messages");
    assert_eq!(jump.name, "Jump to error");
    assert!(jump.enabled && jump.visible_bounds.is_some());
    ui.activate(&mut app, "assistant-jump-to-latest");
    assert!(app.assistant.follow_chat);
    assert!(
        ui.semantics(&app)
            .nodes
            .iter()
            .all(|node| node.id != "assistant-jump-to-latest")
    );
}
