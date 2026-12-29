//! Focused state, routing, isolation and request tests for the optional loopback Local provider.
//! No real network requests or external processes are executed.

use super::*;
use crate::app::settings_page::{Action as SettingsAction, Section};
use reshiki::document::Point;

fn fresh() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app
}

fn local_model(id: &str, is_default: bool) -> codex::Model {
    codex::Model {
        id: id.into(),
        label: id.into(),
        description: String::new(),
        is_default,
        efforts: Vec::new(),
        default_effort: String::new(),
        tiers: Vec::new(),
        default_tier: None,
    }
}

fn codex_model(id: &str, is_default: bool) -> codex::Model {
    serde_json::from_value(serde_json::json!({
        "model": id,
        "displayName": id,
        "isDefault": is_default,
        "defaultReasoningEffort": "medium",
        "supportedReasoningEfforts": [
            {"reasoningEffort": "low", "description": "Fast"},
            {"reasoningEffort": "medium", "description": "Balanced"}
        ]
    }))
    .unwrap()
}

fn source_picture() -> reshiki::pictures::Picture {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 255, 255, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).unwrap();
    reshiki::pictures::Picture::import(&png.into_inner()).unwrap()
}

#[test]
fn local_connect_lifecycle_uses_unchecked_errors_and_honors_cancel() {
    use setup::Connection;

    let mut app = fresh();
    let atom = app.tab.doc.add_atom("C", Point::default());
    let drawing = app.tab.doc.clone();

    assert_eq!(app.assistant_action(Action::Local(true)).units(), 0);
    {
        let choices = app.assistant_choices();
        assert!(choices.local);
        assert_eq!(choices.local_url, "http://127.0.0.1:1234/v1");
        assert!(!choices.busy);
        assert_eq!(choices.model, None);
        assert!(choices.models.is_empty());
        assert_eq!(choices.effort, None);
        assert_eq!(choices.local_connection, None);
    }

    // Explicit Connect starts the local check and marks busy in assistant_choices().
    assert!(app.assistant_action(Action::Connect).units() > 0);
    assert!(app.assistant.busy);
    assert!(app.assistant_choices().busy);
    assert_eq!(app.assistant.connection, Connection::Checking);
    assert_eq!(app.assistant.status, "Connecting to local server…");
    assert_eq!(
        app.assistant_choices().local_connection,
        Some(("Connecting to local server…", false))
    );

    // Local connection errors stay Connection::Unchecked with status/error set.
    let serial = app.assistant.serial;
    let err = "Could not reach the local server. Check the server and URL.";
    assert_eq!(
        app.assistant_action(Action::LocalConnected(serial, Err(err.into())))
            .units(),
        0
    );
    assert!(!app.assistant.busy);
    assert!(!app.assistant_choices().busy);
    assert!(app.assistant.error);
    assert_eq!(app.assistant.status, err);
    assert_eq!(app.assistant.connection, Connection::Unchecked);
    assert_eq!(app.assistant_choices().local_connection, Some((err, true)));
    assert!(app.assistant.account.is_none());
    assert_eq!(app.tab.doc, drawing);

    // Cancelling an in-flight local connect ignores its late completion.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    let cancelled_serial = app.assistant.serial;
    let cancel = app.assistant.cancel.clone();
    assert_eq!(app.assistant_action(Action::Stop).units(), 0);
    assert!(cancel.stopped());
    assert!(!app.assistant.busy);
    assert!(!app.assistant.error);
    assert_eq!(app.assistant.connection, Connection::Cancelled);
    let status = app.assistant.status.clone();
    assert_eq!(
        app.assistant_choices().local_connection,
        Some((status.as_str(), false))
    );
    assert_eq!(
        app.assistant_action(Action::LocalConnected(
            cancelled_serial,
            Ok(codex::Account {
                connected: true,
                models: vec![local_model("stale-model", true)],
            }),
        ))
        .units(),
        0
    );
    assert!(app.assistant.account.is_none());
    assert_eq!(app.assistant.connection, Connection::Cancelled);
    assert_eq!(app.assistant.status, status);
    assert_eq!(
        app.assistant_choices().local_connection,
        Some((status.as_str(), false))
    );

    // Reconnecting succeeds and exposes local models with no Codex effort levels.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    let serial = app.assistant.serial;
    assert_eq!(
        app.assistant_action(Action::LocalConnected(
            serial,
            Ok(codex::Account {
                connected: true,
                models: vec![local_model("qwen2.5", true), local_model("llama3", false)],
            }),
        ))
        .units(),
        0
    );
    assert!(!app.assistant.busy);
    assert!(!app.assistant.error);
    assert_eq!(app.assistant.connection, Connection::Ready);
    assert_eq!(app.assistant.status, "Connected to local server");
    let choices = app.assistant_choices();
    assert_eq!(choices.models.len(), 2);
    assert_eq!(choices.resolved.map(|m| m.id.as_str()), Some("qwen2.5"));
    assert_eq!(choices.effort, None);
    assert_eq!(
        choices.local_connection,
        Some(("Connected to local server", false))
    );
    assert_eq!(app.tab.doc.atoms[0].id, atom);
    assert_eq!(app.tab.doc, drawing);
}

#[test]
fn switching_providers_and_urls_invalidates_connections_and_isolates_conversations() {
    use setup::Connection;

    let mut app = fresh();
    let c = app.tab.doc.add_atom("C", Point::default());
    let o = app.tab.doc.add_atom("O", Point::new(42., 0.));
    app.tab.doc.add_bond(c, o, 1, "plain");
    let drawing = app.tab.doc.clone();

    // Establish Codex state: account, chosen model, conversation, image, draft, in-flight connect.
    let _ = app.assistant_action(Action::Model(Some("gpt-6-sol".into())));
    let _ = app.assistant_action(Action::Replace(true));
    app.assistant.source_image = Some(source_picture());
    app.assistant.record("You", "Codex prompt".into());
    app.assistant.record("Codex", "Codex reply".into());
    app.assistant.draft = Some(Draft {
        proposal: Proposal::default(),
        fragment: Document::default(),
        review: assistant::review::Report::default(),
        revision: app.tab.revision,
        epoch: app.tab.file_epoch,
        replace: vec![c],
    });
    assert!(app.assistant_action(Action::Connect).units() > 0);
    let codex_serial = app.assistant.serial;
    let codex_cancel = app.assistant.cancel.clone();

    // Switching to Local cancels Codex work, clears conversation/data, keeps drawing & Codex model.
    assert_eq!(app.assistant_action(Action::Local(true)).units(), 0);
    assert!(codex_cancel.stopped());
    assert!(!app.assistant.busy);
    assert!(app.assistant.account.is_none());
    assert_eq!(app.assistant.connection, Connection::Unchecked);
    assert!(app.assistant.messages.is_empty());
    assert!(app.assistant.draft.is_none());
    assert!(app.assistant.source_image.is_none());
    assert!(!app.assistant.replace);
    assert_eq!(app.assistant_choices().model, None);
    assert_eq!(
        app.assistant.preferences.model.as_deref(),
        Some("gpt-6-sol")
    );
    assert_eq!(app.tab.doc, drawing);

    // Late Codex results (old serial or current serial while on Local) are ignored.
    for serial in [codex_serial, app.assistant.serial] {
        assert_eq!(
            app.assistant_action(Action::Connected(
                serial,
                Ok(codex::Account {
                    connected: true,
                    models: vec![codex_model("gpt-6-sol", true)],
                }),
            ))
            .units(),
            0
        );
    }
    assert!(app.assistant.account.is_none());
    assert_eq!(app.assistant.connection, Connection::Unchecked);

    // Connect Local, pick a local model, record a local exchange, start another check.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    let serial = app.assistant.serial;
    let _ = app.assistant_action(Action::LocalConnected(
        serial,
        Ok(codex::Account {
            connected: true,
            models: vec![local_model("qwen2.5", true), local_model("llama3", false)],
        }),
    ));
    let _ = app.assistant_action(Action::Model(Some("llama3".into())));
    assert_eq!(app.assistant_choices().model, Some("llama3"));
    assert_eq!(
        app.assistant.preferences.model.as_deref(),
        Some("gpt-6-sol")
    );
    app.assistant.record("You", "Local prompt".into());
    app.assistant.record("Local model", "Local reply".into());
    assert!(app.assistant_action(Action::Connect).units() > 0);
    let local_serial = app.assistant.serial;
    let local_cancel = app.assistant.cancel.clone();

    // Typing a new URL makes no network call, invalidates old connection, separates server history.
    assert_eq!(
        app.assistant_action(Action::LocalUrl("http://127.0.0.1:8080/v1".into()))
            .units(),
        0
    );
    assert!(local_cancel.stopped());
    assert!(!app.assistant.busy);
    assert!(app.assistant.account.is_none());
    assert_eq!(app.assistant.connection, Connection::Unchecked);
    assert!(app.assistant.messages.is_empty());
    assert!(app.assistant.draft.is_none());
    assert_eq!(
        app.assistant_choices().local_url,
        "http://127.0.0.1:8080/v1"
    );
    assert_eq!(app.tab.doc, drawing);

    // Late LocalConnected from the previous URL is dropped.
    let _ = app.assistant_action(Action::LocalConnected(
        local_serial,
        Ok(codex::Account {
            connected: true,
            models: vec![local_model("qwen2.5", true)],
        }),
    ));
    assert!(app.assistant.account.is_none());
    assert_eq!(app.assistant.connection, Connection::Unchecked);

    // Switching back to Codex preserves both provider model choices and blocks late LocalConnected.
    assert_eq!(app.assistant_action(Action::Local(false)).units(), 0);
    assert!(!app.assistant_choices().local);
    assert_eq!(app.assistant_choices().model, Some("gpt-6-sol"));
    assert_eq!(
        app.assistant.preferences.local_model.as_deref(),
        Some("llama3")
    );
    let _ = app.assistant_action(Action::LocalConnected(
        app.assistant.serial,
        Ok(codex::Account {
            connected: true,
            models: vec![local_model("qwen2.5", true)],
        }),
    ));
    assert!(app.assistant.account.is_none());
    assert_eq!(app.assistant.connection, Connection::Unchecked);
    assert_eq!(app.tab.doc, drawing);
}

#[test]
fn local_send_is_text_only_additive_no_improve_no_auto_apply_with_manual_insert() {
    use setup::Connection;

    let mut app = fresh();
    let existing = app.tab.doc.add_atom("N", Point::default());
    app.tab.selected = vec![existing];
    let before = app.tab.doc.clone();

    // Auto-apply enabled for Codex must never apply automatically in Local mode.
    let _ = app.assistant_action(Action::AutoApply(true));
    let _ = app.assistant_action(Action::Local(true));
    app.assistant.connection = Connection::Ready;
    app.assistant.account = Some(codex::Account {
        connected: true,
        models: vec![local_model("qwen2.5", true)],
    });

    // Images, image examples, Codex-only menus, selection replace and Improve are all blocked.
    assert_eq!(app.assistant_action(Action::OpenImage).units(), 0);
    assert!(!app.assistant.reading_image);
    assert_eq!(
        app.assistant_action(Action::Paste { image_only: true })
            .units(),
        0
    );
    assert!(!app.assistant.reading_image);
    assert_eq!(app.assistant_action(Action::ImageExample).units(), 0);
    assert!(!app.assistant.guided_example && app.assistant.source_image.is_none());
    assert_eq!(
        app.assistant_action(Action::ImageRead {
            serial: app.assistant.image_serial,
            epoch: app.tab.file_epoch,
            image_only: false,
            result: Ok(Some(source_picture())),
        })
        .units(),
        0
    );
    assert!(app.assistant.source_image.is_none());
    let _ = app.assistant_action(Action::Menu(Some(Menu::Attachments)));
    assert!(app.assistant.menu.is_none());
    let _ = app.assistant_action(Action::Menu(Some(Menu::Effort)));
    assert!(app.assistant.menu.is_none());
    let _ = app.assistant_action(Action::Menu(Some(Menu::Models)));
    assert_eq!(app.assistant.menu, Some(Menu::Models));
    let _ = app.assistant_action(Action::Replace(true));
    assert!(!app.assistant.replace);
    assert_eq!(app.assistant_action(Action::Improve).units(), 0);
    assert!(!app.assistant.busy);

    // Text paste and explicit local Send work with an empty replacement scope.
    let _ = app.assistant_action(Action::TextPasted {
        serial: app.assistant.image_serial,
        epoch: app.tab.file_epoch,
        text: Some("Draw water".into()),
    });
    assert_eq!(app.assistant.input_text().trim(), "Draw water");
    assert!(app.assistant_action(Action::Send).units() > 0);
    assert!(app.assistant.busy);
    assert_eq!(app.assistant.status, "Asking local model…");
    assert_eq!(
        app.assistant
            .pending_scope
            .as_ref()
            .map(|(_, _, replace)| replace.as_slice()),
        Some(&[][..])
    );
    let sent = app.assistant.messages.last().unwrap();
    assert_eq!(sent.role, "You");
    assert_eq!(sent.text, "Draw water");
    assert!(sent.image.is_none());

    // Local progress polls update running_model, keep empty replace, and assemble preview.
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    app.assistant.progress = Some(rx);
    let mut fragment = Document::default();
    fragment.add_atom("O", Point::new(120., 0.));
    tx.try_send(codex::Progress::Started {
        model: "qwen2.5".into(),
        effort: "Local".into(),
    })
    .unwrap();
    tx.try_send(codex::Progress::Proposal(Box::new(Proposal {
        replace_ids: vec![existing],
        explanation: "Water".into(),
        ..Default::default()
    })))
    .unwrap();
    tx.try_send(codex::Progress::Pass(codex::Pass::Final))
        .unwrap();
    tx.try_send(codex::Progress::Preview(Box::new(fragment.clone())))
        .unwrap();
    let _ = app.assistant_action(Action::Poll);
    assert_eq!(app.assistant.running_model, "qwen2.5 · Local");
    assert_eq!(
        app.assistant
            .pending_scope
            .as_ref()
            .map(|(_, _, replace)| replace.as_slice()),
        Some(&[][..])
    );
    assert_eq!(app.assistant.status, "Layout assembled");

    // Completion records "Local model", keeps empty replace, and never auto-applies.
    let _ = app.assistant_action(Action::Done {
        serial: app.assistant.serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![existing],
        result: Box::new(Ok(assistant::review::Outcome {
            proposal: Proposal {
                replace_ids: vec![existing],
                explanation: "Water".into(),
                ..Default::default()
            },
            document: fragment.clone(),
            review: assistant::review::Report {
                verified: true,
                summary: "Review the local model’s draft before applying it.".into(),
                ..Default::default()
            },
        })),
    });
    assert!(!app.assistant.busy);
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.assistant.messages.last().unwrap().role, "Local model");
    assert_eq!(
        app.assistant.status,
        "Ready for review · Nothing has been applied"
    );
    let draft = app.assistant.draft.as_ref().expect("manual draft retained");
    assert!(draft.replace.is_empty());

    // Neither AutoApply nor Improve touches the draft or drawing in Local mode.
    assert_eq!(app.assistant_action(Action::AutoApply(true)).units(), 0);
    assert_eq!(app.assistant_action(Action::Improve).units(), 0);
    assert!(app.assistant.draft.is_some());
    assert_eq!(app.tab.doc, before);

    // Manual preview editing works without mentioning Codex's Improve layout pass.
    let _ = app.assistant_action(Action::PreviewEdit(assistant::review::Edit::Move {
        target: "molecule:0".into(),
        dx_pt: 6.,
        dy_pt: 0.,
    }));
    let edited_draft = app.assistant.draft.as_ref().unwrap();
    assert_ne!(
        edited_draft.fragment.atoms[0].position,
        fragment.atoms[0].position
    );
    assert!(!edited_draft.review.summary.contains("Improve layout"));
    assert_eq!(app.tab.doc, before);

    // Manual insert (Action::Apply) adds alongside the existing atom as one Undo step.
    let _ = app.assistant_action(Action::Apply);
    assert!(app.assistant.draft.is_none());
    assert_eq!(app.tab.doc.atoms.len(), 2);
    assert!(app.tab.doc.atom(existing).is_some());
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, before);
}

#[test]
fn local_preferences_persist_and_settings_restore_defaults_resets_everything() {
    use setup::Connection;

    let mut app = fresh();
    app.tab.doc.add_atom("C", Point::default());
    let drawing = app.tab.doc.clone();
    assert!(app.assistant_at_defaults());

    let _ = app.assistant_action(Action::Local(true));
    let _ = app.assistant_action(Action::LocalUrl("http://127.0.0.1:8080/v1".into()));
    let _ = app.assistant_action(Action::Model(Some("llama3".into())));
    assert!(!app.assistant_at_defaults());
    assert!(app.assistant.preferences_dirty);
    assert!(app.assistant.needs_poll());

    // Round-trip Preferences persistence keeps provider, URL and local model.
    let encoded = serde_json::to_vec(&app.assistant.preferences).unwrap();
    let loaded: Preferences = serde_json::from_slice(&encoded).unwrap();
    assert!(loaded.local);
    assert_eq!(loaded.local_url, "http://127.0.0.1:8080/v1");
    assert_eq!(loaded.local_model.as_deref(), Some("llama3"));
    assert_eq!(loaded.chosen_model(), Some("llama3"));

    app.assistant.connection = Connection::Ready;
    app.assistant.account = Some(codex::Account {
        connected: true,
        models: vec![local_model("llama3", true)],
    });
    app.assistant.record("You", "Draw methane".into());

    // Settings -> Assistant -> Restore defaults resets provider, URL, models and session.
    let _ = app.update(Message::Settings(SettingsAction::Restore(
        Section::Assistant,
    )));
    assert!(app.assistant_at_defaults());
    assert!(app.assistant.preferences_dirty);
    let choices = app.assistant_choices();
    assert!(!choices.local);
    assert_eq!(choices.local_url, "http://127.0.0.1:1234/v1");
    assert_eq!(choices.model, None);
    assert!(!choices.auto_apply);
    assert!(!choices.busy);
    assert_eq!(app.assistant.preferences.local_model, None);
    assert_eq!(app.assistant.preferences.model, None);
    assert!(app.assistant.account.is_none());
    assert_eq!(app.assistant.connection, Connection::Unchecked);
    assert!(app.assistant.messages.is_empty());
    assert_eq!(app.tab.doc, drawing);
}

#[test]
fn local_poll_never_enters_codex_sign_in_or_typed_failure_states() {
    use setup::Connection;

    let mut app = fresh();
    let _ = app.assistant_action(Action::Local(true));
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    app.assistant.progress = Some(rx);
    tx.try_send(codex::Progress::Catalog(codex::Account {
        connected: false,
        models: vec![],
    }))
    .unwrap();
    let _ = app.assistant_action(Action::Poll);
    assert_eq!(app.assistant.connection, Connection::Unchecked);
    assert!(app.assistant.account.is_none());

    tx.try_send(codex::Progress::ConnectionFailed(
        codex::ConnectionError::ModelsFailed,
    ))
    .unwrap();
    let _ = app.assistant_action(Action::Poll);
    assert_eq!(app.assistant.connection, Connection::Unchecked);
    assert!(app.assistant.error);
    assert!(app.assistant.account.is_none());
}

#[test]
fn local_prompt_is_plain_text_and_keeps_only_local_followups() {
    assert_eq!(request::local_prompt(&[], "Draw caffeine"), "Draw caffeine");
    assert_eq!(
        request::local_prompt(&[("You", "Draw caffeine")], "Draw caffeine"),
        "Draw caffeine"
    );
    let followup = request::local_prompt(
        &[
            ("You", "Draw alcohol"),
            ("Local model", "Which alcohol would you like?"),
            ("ReShiki", "Stopped before a preview was ready."),
        ],
        "Ethanol",
    );
    assert!(followup.contains("You: Draw alcohol"));
    assert!(followup.contains("Local model: Which alcohol would you like?"));
    assert!(followup.contains("Ethanol"));
    assert!(!followup.contains("ReShiki"));
}

#[test]
fn local_send_and_retry_require_ready_blocking_unchecked_cmd_enter() {
    use setup::Connection;

    let mut app = fresh();
    let drawing = app.tab.doc.clone();
    assert_eq!(app.assistant_action(Action::Local(true)).units(), 0);
    let _ = app.assistant_action(Action::SetPrompt("Draw ethanol".into()));
    assert_eq!(app.assistant.connection, Connection::Unchecked);

    // Cmd/Ctrl+Enter dispatches Action::Send even while the Send button is disabled.
    assert_eq!(app.update(Message::Assistant(Action::Send)).units(), 0);
    assert!(!app.assistant.busy);
    assert!(app.assistant.messages.is_empty());
    assert!(app.assistant.tab.is_none());
    assert_eq!(app.assistant.input_text(), "Draw ethanol");
    assert_eq!(app.tab.doc, drawing);

    // Failed local connection checks stay Unchecked and continue blocking Send.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    let serial = app.assistant.serial;
    let _ = app.assistant_action(Action::LocalConnected(serial, Err("server offline".into())));
    assert_eq!(app.assistant.connection, Connection::Unchecked);
    assert_eq!(app.update(Message::Assistant(Action::Send)).units(), 0);
    assert!(!app.assistant.busy);
    assert!(app.assistant.messages.is_empty());

    // Cancelled local connection checks also block Send.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    let _ = app.assistant_action(Action::Stop);
    assert_eq!(app.assistant.connection, Connection::Cancelled);
    assert_eq!(app.update(Message::Assistant(Action::Send)).units(), 0);
    assert!(!app.assistant.busy);
    assert!(app.assistant.messages.is_empty());

    // Once Ready, explicit Send succeeds.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    let serial = app.assistant.serial;
    let _ = app.assistant_action(Action::LocalConnected(
        serial,
        Ok(codex::Account {
            connected: true,
            models: vec![local_model("qwen2.5", true)],
        }),
    ));
    assert_eq!(app.assistant.connection, Connection::Ready);
    assert!(app.update(Message::Assistant(Action::Send)).units() > 0);
    assert!(app.assistant.busy);
    assert_eq!(app.assistant.messages.len(), 1);

    // If a failed request later loses Ready, Retry does not start or overwrite composer input.
    let _ = app.assistant_action(Action::Done {
        serial: app.assistant.serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![],
        result: Box::new(Err("Local server timed out".into())),
    });
    assert!(app.assistant.retry);
    app.assistant.connection = Connection::Unchecked;
    let _ = app.assistant_action(Action::SetPrompt("Draft kept".into()));
    assert_eq!(app.assistant_action(Action::Retry).units(), 0);
    assert!(!app.assistant.busy);
    assert_eq!(app.assistant.input_text(), "Draft kept");
}

#[test]
fn provider_and_url_switches_clear_unsent_input_to_prevent_inadvertent_send() {
    use setup::Connection;

    let mut app = fresh();
    // Codex -> Local clears unsent Codex text.
    let _ = app.assistant_action(Action::SetPrompt("Codex-only prompt".into()));
    assert_eq!(app.assistant_action(Action::Local(true)).units(), 0);
    assert!(app.assistant.input_text().is_empty());
    app.assistant.connection = Connection::Ready;
    assert_eq!(app.assistant_action(Action::Send).units(), 0);
    assert!(!app.assistant.busy && app.assistant.messages.is_empty());

    // Changing Local URL clears unsent Local text and resets Ready.
    let _ = app.assistant_action(Action::SetPrompt("Server A prompt".into()));
    assert_eq!(
        app.assistant_action(Action::LocalUrl("http://127.0.0.1:8080/v1".into()))
            .units(),
        0
    );
    assert!(app.assistant.input_text().is_empty());
    assert_eq!(app.assistant.connection, Connection::Unchecked);
    assert_eq!(app.assistant_action(Action::Send).units(), 0);
    assert!(!app.assistant.busy && app.assistant.messages.is_empty());

    // Local -> Codex clears unsent Local text so Codex's Unchecked Send cannot submit it.
    app.assistant.connection = Connection::Ready;
    let _ = app.assistant_action(Action::SetPrompt("Private local prompt".into()));
    assert_eq!(app.assistant_action(Action::Local(false)).units(), 0);
    assert!(app.assistant.input_text().is_empty());
    assert_eq!(app.assistant_action(Action::Send).units(), 0);
    assert!(!app.assistant.busy && app.assistant.messages.is_empty());
}

#[test]
fn local_connection_feedback_shows_only_connection_checks_and_resets_on_change() {
    let mut app = fresh();
    assert_eq!(app.assistant_choices().local_connection, None);

    let _ = app.assistant_action(Action::Local(true));
    assert_eq!(app.assistant_choices().local_connection, None);

    // Connection check updates local_connection.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    assert_eq!(
        app.assistant_choices().local_connection,
        Some(("Connecting to local server…", false))
    );
    let serial = app.assistant.serial;
    let _ = app.assistant_action(Action::LocalConnected(
        serial,
        Ok(codex::Account {
            connected: true,
            models: vec![local_model("qwen2.5", true)],
        }),
    ));
    assert_eq!(
        app.assistant_choices().local_connection,
        Some(("Connected to local server", false))
    );

    // Chat activity, chat errors, preference save errors and Reject never leak into local_connection.
    let _ = app.assistant_action(Action::SetPrompt("Draw water".into()));
    assert!(app.assistant_action(Action::Send).units() > 0);
    assert_eq!(app.assistant.status, "Asking local model…");
    assert_eq!(
        app.assistant_choices().local_connection,
        Some(("Connected to local server", false))
    );
    let _ = app.assistant_action(Action::Done {
        serial: app.assistant.serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![],
        result: Box::new(Err(
            "Local model returned an invalid drawing proposal.".into()
        )),
    });
    assert!(app.assistant.error);
    assert_eq!(
        app.assistant_choices().local_connection,
        Some(("Connected to local server", false))
    );
    let _ = app.assistant_action(Action::PreferencesSaved(Err("read-only".into())));
    assert!(app.assistant_choices().save_error.is_some());
    assert_eq!(
        app.assistant_choices().local_connection,
        Some(("Connected to local server", false))
    );
    let _ = app.assistant_action(Action::Reject);
    assert_eq!(
        app.assistant_choices().local_connection,
        Some(("Connected to local server", false))
    );

    // Connection error surfaces with is_error = true, then clears on URL change.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    let serial = app.assistant.serial;
    let err = "Use a loopback IP address such as http://127.0.0.1:1234/v1";
    let _ = app.assistant_action(Action::LocalConnected(serial, Err(err.into())));
    assert_eq!(app.assistant_choices().local_connection, Some((err, true)));
    let _ = app.assistant_action(Action::LocalUrl("http://127.0.0.1:8080/v1".into()));
    assert_eq!(app.assistant_choices().local_connection, None);

    // Resetting while a check is in flight clears stale "Connecting…" feedback.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    assert_eq!(
        app.assistant_choices().local_connection,
        Some(("Connecting to local server…", false))
    );
    let _ = app.assistant_action(Action::Reset);
    assert_eq!(app.assistant_choices().local_connection, None);

    // Switching back to Codex clears local_connection.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    let serial = app.assistant.serial;
    let _ = app.assistant_action(Action::LocalConnected(
        serial,
        Ok(codex::Account {
            connected: true,
            models: vec![local_model("qwen2.5", true)],
        }),
    ));
    assert_eq!(
        app.assistant_choices().local_connection,
        Some(("Connected to local server", false))
    );
    let _ = app.assistant_action(Action::Local(false));
    assert_eq!(app.assistant_choices().local_connection, None);
    assert!(app.assistant.local_connection.is_none());
}

#[test]
fn insert_after_preview_edit_clears_preview_so_connect_stop_leaves_no_duplicate_draft() {
    use setup::Connection;

    let mut app = fresh();
    let _ = app.assistant_action(Action::Local(true));
    app.assistant.connection = Connection::Ready;
    app.assistant.account = Some(codex::Account {
        connected: true,
        models: vec![local_model("qwen2.5", true)],
    });
    let _ = app.assistant_action(Action::SetPrompt("Draw water".into()));
    assert!(app.assistant_action(Action::Send).units() > 0);
    let mut fragment = Document::default();
    fragment.add_atom("O", Point::new(80., 0.));
    let _ = app.assistant_action(Action::Done {
        serial: app.assistant.serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![],
        result: Box::new(Ok(assistant::review::Outcome {
            proposal: Proposal {
                explanation: "Water".into(),
                ..Default::default()
            },
            document: fragment,
            review: assistant::review::Report::default(),
        })),
    });

    // PreviewEdit populates assistant.preview; Apply (Insert) must clear all stale preview state.
    let _ = app.assistant_action(Action::PreviewEdit(assistant::review::Edit::Move {
        target: "molecule:0".into(),
        dx_pt: 6.,
        dy_pt: 0.,
    }));
    assert!(app.assistant.preview.is_some());
    assert!(app.assistant.pending_scope.is_some());
    let _ = app.assistant_action(Action::Apply);
    assert_eq!(app.tab.doc.atoms.len(), 1);
    assert!(app.assistant.draft.is_none());
    assert!(app.assistant.preview.is_none());
    assert!(app.assistant.preview_target.is_none());
    assert!(app.assistant.pending_scope.is_none());
    assert!(app.assistant.pending_proposal.is_none());
    let applied_doc = app.tab.doc.clone();

    // Connect -> Stop after Insert must not recreate an insertable draft or retained preview.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    assert_eq!(app.assistant_action(Action::Stop).units(), 0);
    assert_eq!(app.assistant.connection, Connection::Cancelled);
    assert!(!app.assistant.busy);
    assert!(app.assistant.draft.is_none());
    assert!(app.assistant.preview.is_none());
    assert_eq!(app.tab.doc, applied_doc);
}

#[test]
fn local_connect_clears_stale_retry_so_failed_reconnect_cannot_retry_old_prompt() {
    use setup::Connection;

    let mut app = fresh();
    let _ = app.assistant_action(Action::Local(true));
    app.assistant.connection = Connection::Ready;
    app.assistant.account = Some(codex::Account {
        connected: true,
        models: vec![local_model("qwen2.5", true)],
    });
    let _ = app.assistant_action(Action::SetPrompt("Draw methane".into()));
    assert!(app.assistant_action(Action::Send).units() > 0);
    let _ = app.assistant_action(Action::Done {
        serial: app.assistant.serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![],
        result: Box::new(Err("Local server timed out".into())),
    });
    assert!(app.assistant.retry);
    let message_count = app.assistant.messages.len();

    // Starting a Local connection check clears the stale retry flag.
    assert!(app.assistant_action(Action::Connect).units() > 0);
    assert!(!app.assistant.retry);
    let serial = app.assistant.serial;
    let err = "Could not reach the local server. Check the server and URL.";
    assert_eq!(
        app.assistant_action(Action::LocalConnected(serial, Err(err.into())))
            .units(),
        0
    );
    assert!(!app.assistant.retry);
    assert_eq!(app.assistant.connection, Connection::Unchecked);
    assert_eq!(app.assistant_choices().local_connection, Some((err, true)));

    // Retry after failed reconnect is a no-op and keeps unsent input and history intact.
    let _ = app.assistant_action(Action::SetPrompt("Unsent note".into()));
    assert_eq!(app.assistant_action(Action::Retry).units(), 0);
    assert!(!app.assistant.busy);
    assert_eq!(app.assistant.input_text(), "Unsent note");
    assert_eq!(app.assistant.messages.len(), message_count);
}

#[test]
fn fast_failed_local_done_preserves_queued_catalog_without_retaining_preview_or_stale_serial() {
    use setup::Connection;

    let mut app = fresh();
    app.tab.doc.add_atom("C", Point::default());
    let drawing = app.tab.doc.clone();
    let _ = app.assistant_action(Action::Local(true));
    let _ = app.assistant_action(Action::Model(Some("removed-model".into())));
    app.assistant.connection = Connection::Ready;
    app.assistant.account = Some(codex::Account {
        connected: true,
        models: vec![local_model("removed-model", true)],
    });
    let _ = app.assistant_action(Action::SetPrompt("Draw ethanol".into()));
    assert!(app.assistant_action(Action::Send).units() > 0);
    let serial = app.assistant.serial;

    // Queue a refreshed Catalog (plus an unpolled Preview) and deliver a fast failed Done before Poll.
    let (tx, rx) = tokio::sync::mpsc::channel(4);
    app.assistant.progress = Some(rx);
    let mut unpolled_preview = Document::default();
    unpolled_preview.add_atom("O", Point::new(80., 0.));
    tx.try_send(codex::Progress::Catalog(codex::Account {
        connected: true,
        models: vec![local_model("replacement-model", true)],
    }))
    .unwrap();
    tx.try_send(codex::Progress::Preview(Box::new(unpolled_preview)))
        .unwrap();

    // A stale serial must not consume the queued catalog or finish the active request.
    assert_eq!(
        app.assistant_action(Action::Done {
            serial: serial.wrapping_add(1),
            epoch: app.tab.file_epoch,
            revision: app.tab.revision,
            replace: vec![],
            result: Box::new(Err("stale failure".into())),
        })
        .units(),
        0
    );
    assert!(app.assistant.busy);
    assert_eq!(
        app.assistant_choices()
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        vec!["removed-model"]
    );

    // The matching fast failed Done drains only the latest Catalog, keeping preview/draft empty.
    let err = "removed-model is no longer available. Choose a model or use Default.";
    let _ = app.assistant_action(Action::Done {
        serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
        replace: vec![],
        result: Box::new(Err(err.into())),
    });
    assert!(!app.assistant.busy);
    assert!(app.assistant.error);
    assert_eq!(app.assistant.status, err);
    assert!(app.assistant.progress.is_none());
    assert_eq!(app.assistant.connection, Connection::Ready);
    assert_eq!(
        app.assistant_choices()
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        vec!["replacement-model"]
    );
    assert!(app.assistant.preview.is_none());
    assert!(app.assistant.draft.is_none());
    assert_eq!(app.tab.doc, drawing);
}

/// A local draft waiting for review, with the connected composer in view.
fn local_draft() -> App {
    let mut app = fresh();
    app.assistant.preferences.local = true;
    app.assistant.connection = setup::Connection::Ready;
    let size = iced::Size::new(1024., 700.);
    let _ = app.update(Message::WindowSize(size));
    let _ = app.update(Message::Inspector(InspectorTab::Assistant));
    let mut fragment = Document::default();
    fragment.add_atom("O", Point::default());
    app.assistant.draft = Some(Draft {
        proposal: Proposal::default(),
        fragment,
        review: Default::default(),
        revision: app.tab.revision,
        epoch: app.tab.file_epoch,
        replace: vec![],
    });
    app
}

fn key(named: iced::keyboard::key::Named, code: iced::keyboard::key::Code) -> iced::Event {
    let key = iced::keyboard::Key::Named(named);
    iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
        modified_key: key.clone(),
        key,
        physical_key: iced::keyboard::key::Physical::Code(code),
        location: iced::keyboard::Location::Standard,
        modifiers: iced::keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

#[tokio::test]
async fn native_tree_edits_and_focuses_the_prompt() {
    use crate::app::drawing_polish_qa::Ui;
    use accesskit::{Action as Native, ActionData, ActionRequest, TreeId};
    use iced::advanced::widget::{Operation, operation};
    use reshiki::accessibility::{
        FocusControl, SetValue,
        tree::{NativeTree, Request},
    };

    let size = iced::Size::new(1024., 700.);
    let mut app = local_draft();
    app.assistant.draft = None;
    let _ = app.assistant_action(Action::SetPrompt("Draw water".into()));
    let mut ui = Ui::new(size, false).await;
    let snapshot = ui.semantics(&app);
    assert!(snapshot.duplicate_ids.is_empty());

    // What the platform adapter receives, not only the widget snapshot.
    let mut tree = NativeTree::default();
    let update = tree
        .update(&snapshot, "ReShiki", iced::Rectangle::with_size(size), 1.)
        .unwrap();
    let (target, prompt) = update
        .nodes
        .iter()
        .find(|(_, node)| node.author_id() == Some("assistant-input"))
        .expect("the prompt is in the native tree");
    assert_eq!(prompt.role(), accesskit::Role::MultilineTextInput);
    assert_eq!(prompt.label(), Some("Assistant prompt"));
    assert_eq!(prompt.value(), Some("Draw water"));
    assert!(!prompt.is_disabled());
    for action in [Native::SetValue, Native::Focus, Native::ScrollIntoView] {
        assert!(prompt.supports_action(action), "{action:?}");
    }

    // Set a value of two lines through the request path assistive tools use.
    let request = |action, data| ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node: *target,
        data,
    };
    let text = "Draw ethanol\nand acetone";
    let Some(Request::SetValue(id, value)) = tree.resolve(&request(
        Native::SetValue,
        Some(ActionData::Value(text.into())),
    )) else {
        panic!("the prompt takes a value")
    };
    let mut set = SetValue::<Message>::new(id, value);
    ui.operate(&app, &mut operation::black_box(&mut set));
    let operation::Outcome::Some(message) = set.finish() else {
        panic!("the live prompt accepts the value")
    };
    let _ = app.update(message);
    assert_eq!(app.assistant.input_text(), text);
    let node = |ui: &mut Ui, app: &App, id: &str| {
        ui.semantics(app)
            .nodes
            .into_iter()
            .find(|node| node.id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
    };
    let prompt = node(&mut ui, &app, "assistant-input");
    assert_eq!(prompt.value.as_deref(), Some(text));
    assert!(!prompt.focused);
    assert!(node(&mut ui, &app, "assistant-send").enabled);

    // Later typing goes after the text that was set.
    let _ = app.assistant_action(Action::Input(text_editor::Action::Edit(
        text_editor::Edit::Insert('!'),
    )));
    assert_eq!(app.assistant.input_text(), format!("{text}!"));

    let Some(Request::Focus(id)) = tree.resolve(&request(Native::Focus, None)) else {
        panic!("the prompt takes focus")
    };
    let mut focus: Box<dyn Operation> = Box::new(FocusControl::new(id));
    loop {
        ui.operate(&app, focus.as_mut());
        let operation::Outcome::Chain(next) = focus.finish() else {
            break;
        };
        focus = next;
    }
    assert!(node(&mut ui, &app, "assistant-input").focused);

    // The focused prompt takes ordinary keys, and the tree follows.
    let letter = iced::keyboard::Key::Character("x".into());
    let typed = iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
        modified_key: letter.clone(),
        key: letter,
        physical_key: iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::KeyX),
        location: iced::keyboard::Location::Standard,
        modifiers: iced::keyboard::Modifiers::empty(),
        text: Some("x".into()),
        repeat: false,
    });
    ui.event(&mut app, typed, &mut iced::advanced::clipboard::Null);
    let backspace = key(
        iced::keyboard::key::Named::Backspace,
        iced::keyboard::key::Code::Backspace,
    );
    let value = |ui: &mut Ui, app: &App| node(ui, app, "assistant-input").value;
    assert_eq!(value(&mut ui, &app), Some(format!("{text}!x")));
    ui.event(&mut app, backspace, &mut iced::advanced::clipboard::Null);
    assert_eq!(value(&mut ui, &app), Some(format!("{text}!")));
}

#[tokio::test]
async fn draft_buttons_report_their_live_state_and_work_from_the_keyboard() {
    use crate::app::drawing_polish_qa::Ui;
    use iced::advanced::clipboard::Null;
    use iced::keyboard::key::{Code, Named};
    use reshiki::accessibility::Role;

    const INSERT: &str = "assistant-apply-draft";
    const DISCARD: &str = "assistant-discard-draft";
    let size = iced::Size::new(1024., 700.);
    let find =
        |ui: &mut Ui, app: &App, id: &str| ui.semantics(app).nodes.into_iter().find(|n| n.id == id);

    let mut app = local_draft();
    let mut ui = Ui::new(size, false).await;
    for (id, name) in [(INSERT, "Insert"), (DISCARD, "Discard")] {
        let button = find(&mut ui, &app, id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(button.name, name);
        assert_eq!(button.role, Role::Button);
        assert!(button.enabled, "{id}");
    }

    // A replacement for a drawing that has changed can only be discarded.
    app.assistant.draft.as_mut().unwrap().replace = vec![1];
    app.tab.revision += 1;
    assert!(!find(&mut ui, &app, INSERT).unwrap().enabled);
    assert!(find(&mut ui, &app, DISCARD).unwrap().enabled);
    app.assistant.busy = true;
    assert!(!find(&mut ui, &app, DISCARD).unwrap().enabled);

    // The hosted provider names the same command Apply.
    app.assistant.busy = false;
    app.assistant.preferences.local = false;
    assert_eq!(find(&mut ui, &app, INSERT).unwrap().name, "Apply");

    for (id, inserted) in [(INSERT, 1), (DISCARD, 0)] {
        // Assistive technology presses the button.
        let mut app = local_draft();
        let mut ui = Ui::new(size, false).await;
        ui.activate(&mut app, id);
        assert!(app.assistant.draft.is_none(), "{id}");
        assert_eq!(app.tab.doc.atoms.len(), inserted, "{id}");

        // Tab reaches it, scrolling it into view, and Return presses it.
        let mut app = local_draft();
        let mut ui = Ui::new(size, false).await;
        for _ in 0..200 {
            if find(&mut ui, &app, id).is_some_and(|button| button.focused) {
                break;
            }
            ui.event(&mut app, key(Named::Tab, Code::Tab), &mut Null);
        }
        let button = find(&mut ui, &app, id).unwrap();
        assert!(button.focused && button.visible_bounds.is_some(), "{id}");
        ui.event(&mut app, key(Named::Enter, Code::Enter), &mut Null);
        assert!(app.assistant.draft.is_none(), "{id}");
        assert_eq!(app.tab.doc.atoms.len(), inserted, "{id}");
        assert_eq!(app.tab.history.undo_frames().len(), inserted, "{id}");
        for id in [INSERT, DISCARD] {
            assert!(find(&mut ui, &app, id).is_none(), "{id} left the tree");
        }
        assert!(ui.semantics(&app).nodes.iter().all(|node| !node.focused));
    }
}

#[tokio::test]
async fn draft_review_is_read_before_its_buttons() {
    use crate::app::drawing_polish_qa::Ui;
    use reshiki::accessibility::{Role, tree::NativeTree};

    let size = iced::Size::new(1024., 700.);
    let mut app = local_draft();
    let draft = app.assistant.draft.as_mut().unwrap();
    draft.proposal.explanation = "Water".into();
    draft.review = assistant::review::Report {
        summary: "Review the draft.".into(),
        changes: vec!["Added water".into()],
        // Model text can be empty or longer than a native name may be.
        issues: vec!["Check the charge".into(), " ".into(), "é".repeat(4096)],
        notes: vec!["Drawn at the default size".into()],
        ..Default::default()
    };
    let mut ui = Ui::new(size, false).await;
    let snapshot = ui.semantics(&app);
    let review: Vec<_> = snapshot
        .nodes
        .iter()
        .filter(|node| node.id.starts_with("assistant-draft-"))
        .collect();
    let long = review
        .iter()
        .find(|node| node.id == "assistant-draft-warning-2")
        .unwrap();
    assert!(long.name.len() <= 4096 && long.name.ends_with('…'));
    assert_eq!(
        review
            .iter()
            .filter(|node| node.id != long.id)
            .map(|node| (node.role, node.name.as_str()))
            .collect::<Vec<_>>(),
        [
            (Role::Status, "Draft preview · Not checked"),
            (Role::Image, "Draft preview: Water"),
            (
                Role::StaticText,
                "Insert adds these editable objects to your drawing"
            ),
            (Role::StaticText, "Added water"),
            (Role::StaticText, "Review the draft."),
            (Role::StaticText, "Warning: Check the charge"),
            (Role::StaticText, "Drawn at the default size"),
        ]
    );
    let position = |id: &str| snapshot.nodes.iter().position(|node| node.id == id);
    assert!(position("assistant-draft-note-0") < position("assistant-apply-draft"));
    // One rejected name would drop every control from the native tree.
    NativeTree::default()
        .update(&snapshot, "ReShiki", iced::Rectangle::with_size(size), 1.)
        .unwrap();

    // Why Insert is disabled is announced too.
    app.assistant.draft.as_mut().unwrap().replace = vec![1];
    app.tab.revision += 1;
    assert!(
        ui.semantics(&app)
            .nodes
            .iter()
            .any(|node| node.id == "assistant-draft-outdated" && node.role == Role::Status)
    );
}
