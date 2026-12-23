use super::*;

#[tokio::test]
#[ignore = "Opt-in real Assistant widget-tree accessibility check"]
async fn setup_controls_expose_live_state_and_next_actions() {
    use iced::advanced::{renderer::Headless, widget::operation};
    use iced_runtime::{UserInterface, user_interface::Cache};
    use reshiki::accessibility::Collect;

    let mut renderer =
        <iced::Renderer as Headless>::new(iced::Font::default(), iced::Pixels(16.), None)
            .await
            .unwrap();
    let size = iced::Size::new(400., 850.);
    let (mut app, _) = App::new();
    for state in [
        Connection::Ready,
        Connection::SignInRequired,
        Connection::SignInCommandCopied,
        Connection::Failed(codex::ConnectionError::HandshakeFailed),
        Connection::Failed(codex::ConnectionError::MissingInstallation),
        Connection::Checking,
    ] {
        app.assistant.connection = state;
        app.assistant.busy = state == Connection::Checking;
        let mut ui = UserInterface::build(app.assistant_panel(), size, Cache::new(), &mut renderer);
        let mut collect = Collect::new(iced::Rectangle::with_size(size));
        ui.operate(&renderer, &mut operation::black_box(&mut collect));
        let snapshot = collect.snapshot();
        assert!(snapshot.duplicate_ids.is_empty());
        let expected: &[&str] = match state {
            Connection::Ready => &[],
            Connection::SignInRequired => &["assistant.setup.sign-in", "assistant.setup.reconnect"],
            Connection::Checking => &["assistant.setup.cancel"],
            Connection::Failed(codex::ConnectionError::MissingInstallation) => {
                &["assistant.setup.test", "assistant.setup.help"]
            }
            _ => &["assistant.setup.test"],
        };
        let next: Vec<_> = snapshot
            .nodes
            .iter()
            .filter(|node| {
                node.id.starts_with("assistant.setup.") && node.id != "assistant.setup.example"
            })
            .map(|node| (node.id.as_str(), node.enabled))
            .collect();
        assert_eq!(
            next,
            expected.iter().map(|&id| (id, true)).collect::<Vec<_>>()
        );
    }
}

#[tokio::test]
async fn composer_shows_scope_and_effective_edit_mode() {
    use crate::app::drawing_polish_qa::Ui;
    use crate::app::{InspectorTab, Message};
    use iced::Size;

    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.assistant.connection = Connection::Ready;
    app.assistant.preferences.auto_apply = true;
    let size = Size::new(1024., 700.);
    // Entering the compact layout closes the inspector, so resize before opening it.
    let _ = app.update(Message::WindowSize(size));
    let _ = app.update(Message::Inspector(InspectorTab::Assistant));
    let mut ui = Ui::new(size, false).await;
    for (guided_example, requires_apply) in [(false, false), (true, false), (false, true)] {
        app.assistant.guided_example = guided_example;
        app.assistant.requires_apply = requires_apply;
        app.assistant.replace = !app.assistant.replace;
        let review_required = guided_example || requires_apply;
        let snapshot = ui.semantics(&app);
        let node = |id| snapshot.nodes.iter().find(|node| node.id == id);
        let scope = node("assistant-replace-selection").expect("assistant-replace-selection");
        assert!(scope.enabled && scope.visible_bounds.is_some());
        assert_eq!(scope.name, "Replace selection");
        assert_eq!(scope.checked, Some(app.assistant.replace));
        let review =
            node("assistant-edit-mode-review-first").expect("assistant-edit-mode-review-first");
        let automatic = node("assistant-edit-mode-apply-automatically")
            .expect("assistant-edit-mode-apply-automatically");
        assert!(review.visible_bounds.is_some(), "Review first is visible");
        assert!(
            automatic.visible_bounds.is_some(),
            "Apply automatically is visible"
        );
        assert_eq!(review.checked, Some(review_required));
        assert_eq!(automatic.checked, Some(!review_required));
        assert_eq!(automatic.enabled, !review_required);
        assert!(app.assistant.preferences.auto_apply);
    }
}

#[test]
fn example_is_local_and_preserves_the_drawing_until_apply() {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.assistant.preferences.auto_apply = true;
    let original = app.tab.doc.clone();
    let task = app.assistant_action(Action::ImageExample);
    assert!(task.units() > 0); // Only local chat scrolling; no model request.
    assert!(!app.assistant.busy);
    assert!(app.assistant.guided_example);
    assert!(app.assistant.source_image.is_some());
    assert_eq!(app.tab.doc, original);
    let doc = reference().unwrap();
    assert_eq!(
        doc.atoms
            .iter()
            .map(|a| a.element.as_str())
            .collect::<Vec<_>>(),
        ["C", "C", "O"]
    );
    assert_eq!(doc.bonds.len(), 2);
    assert_eq!(
        doc.bonds.iter().map(|b| (b.a, b.b)).collect::<Vec<_>>(),
        [(1, 2), (2, 3)]
    );
    assert!(doc.bonds.iter().all(|b| b.order == 1));
    assert!(
        doc.atoms
            .iter()
            .all(|a| a.charge == 0 && a.stereo.is_none())
    );
    let _ = app.assistant_done(
        app.assistant.serial,
        app.tab.file_epoch,
        app.tab.revision,
        vec![],
        Box::new(Ok(reshiki::assistant::review::Outcome {
            proposal: Default::default(),
            document: doc,
            review: reshiki::assistant::review::Report {
                verified: true,
                ..Default::default()
            },
        })),
    );
    assert!(app.assistant.draft.is_some());
    assert_eq!(app.tab.doc, original);
    // Changing the next attachment must not let the preference apply the
    // already-completed guided draft from the previous source.
    let source = app.assistant.source_image.clone().unwrap();
    let _ = app.assistant_action(Action::ImageRead {
        serial: app.assistant.image_serial,
        epoch: app.tab.file_epoch,
        image_only: true,
        result: Ok(Some(source)),
    });
    assert!(!app.assistant.guided_example);
    assert!(app.assistant.requires_apply);
    assert_eq!(app.assistant_action(Action::AutoApply(true)).units(), 0);
    assert_eq!(app.tab.doc, original);
    let _ = app.assistant_action(Action::Apply);
    assert_eq!(app.tab.doc.atoms.len(), 3);
    let reopened = Document::from_json(&serde_json::to_vec(&app.tab.doc).unwrap()).unwrap();
    assert_eq!(reopened, app.tab.doc);
    let _ = app.update(Message::Undo);
    assert_eq!(app.tab.doc, original);
}

#[test]
fn setup_help_runs_in_a_task_and_only_failure_changes_status() {
    for help in [Help::Setup, Help::Install, Help::SignIn] {
        let (mut app, _) = App::new();
        app.assistant.status = "Existing status".into();
        app.assistant.error = true;
        let task = app.assistant_action(Action::SetupHelp(help));
        assert!(task.units() > 0);
        assert_eq!(app.assistant.status, "Existing status");
        assert!(app.assistant.error);

        let task = app.assistant_action(Action::SetupHelpOpened(help, Ok(())));
        assert_eq!(task.units(), 0);
        assert_eq!(app.assistant.status, "Existing status");
        assert!(app.assistant.error);

        app.assistant.error = false;
        let task = app.assistant_action(Action::SetupHelpOpened(
            help,
            Err("Browser launch failed".into()),
        ));
        assert_eq!(task.units(), 0);
        assert_eq!(
            app.assistant.status,
            format!("Could not open the browser. Visit {}", help.url())
        );
        assert!(app.assistant.error);
    }
}

#[test]
fn status_repeats_only_the_failure_the_card_shows() {
    use codex::ConnectionError::{HandshakeFailed, MissingInstallation};
    let missing = Connection::Failed(MissingInstallation);
    assert!(missing.repeats(&MissingInstallation.to_string()));
    assert!(!missing.repeats(&HandshakeFailed.to_string()));
    assert!(!missing.repeats("Could not open the browser. Visit https://example.com"));
    assert!(Connection::SignInRequired.repeats(SIGN_IN_STATUS));
    assert!(!Connection::SignInRequired.repeats("Connected to Codex"));
    for state in [
        Connection::Unchecked,
        Connection::Checking,
        Connection::Ready,
        Connection::Cancelled,
    ] {
        assert!(!state.repeats(SIGN_IN_STATUS));
        assert!(!state.repeats(&MissingInstallation.to_string()));
    }
}

#[tokio::test]
async fn wave_one_connected_assistant_puts_edit_mode_in_the_composer() {
    use crate::app::drawing_polish_qa::Ui;
    let (mut app, _) = App::new();
    app.assistant.connection = Connection::Ready;
    let mut ui = Ui::new(iced::Size::new(1024., 700.), false).await;
    let _ = app.update(Message::Inspector(crate::app::InspectorTab::Assistant));
    let nodes = ui.semantics(&app).nodes;
    let review = nodes
        .iter()
        .find(|node| node.id == "assistant-edit-mode-review-first")
        .unwrap();
    let send = nodes
        .iter()
        .find(|node| node.id == "assistant-send")
        .unwrap();
    assert!((review.bounds.center_y() - send.bounds.center_y()).abs() <= 1.);
    assert!(send.value.as_deref().is_some_and(|detail| {
        [
            "request",
            "conversation",
            "drawing data",
            "attachments",
            "Codex",
        ]
        .into_iter()
        .all(|item| detail.contains(item))
    }));
    assert!(nodes.iter().all(|node| node.id != "assistant.setup.test"));
}

#[tokio::test]
async fn wave_one_missing_codex_can_retry_after_installing() {
    use crate::app::{InspectorTab, drawing_polish_qa::Ui};
    let (mut app, _) = App::new();
    app.assistant.connection = Connection::Failed(codex::ConnectionError::MissingInstallation);
    let _ = app.update(Message::Inspector(InspectorTab::Assistant));
    let mut ui = Ui::new(iced::Size::new(1024., 700.), false).await;
    assert!(
        ui.semantics(&app)
            .nodes
            .iter()
            .any(|node| { node.id == "assistant.setup.help" && node.enabled })
    );
    ui.activate(&mut app, "assistant.setup.test");
    assert_eq!(app.assistant.connection, Connection::Checking);
}

#[test]
fn local_setup_copy_names_the_server_and_keeps_codex_copy() {
    assert_eq!(
        Connection::Unchecked.copy(true).title,
        LOCAL_UNCHECKED_TITLE
    );
    assert_eq!(Connection::Checking.copy(true).title, LOCAL_CHECKING_TITLE);
    assert_eq!(Connection::Ready.copy(true).title, LOCAL_READY_TITLE);
    assert_eq!(Connection::Unchecked.copy(false).title, UNCHECKED_TITLE);
    assert_eq!(Connection::Ready.copy(false).title, READY_TITLE);
}

/// Local requests carry text only; the disclosure must say so and never name Codex.
#[test]
fn local_transfer_note_discloses_text_only() {
    assert!(LOCAL_TRANSFER.contains("request and this conversation's text"));
    assert!(LOCAL_TRANSFER.contains("loopback address"));
    assert!(LOCAL_TRANSFER.contains("No drawing data, selection or images"));
    assert!(!LOCAL_TRANSFER.contains("Codex"));
}

/// Local mode drops image, selection and automatic-apply controls, keeps Send
/// visible in a narrow dock, and only tests a server once an address is set.
#[tokio::test]
async fn local_mode_shows_text_controls_and_honest_sharing() {
    use crate::app::drawing_polish_qa::Ui;
    use crate::app::{InspectorTab, Message};
    use iced::Size;

    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.assistant.preferences.local = true;
    app.assistant.preferences.local_url = "http://127.0.0.1:1234/v1".into();
    app.assistant.connection = Connection::Ready;
    let size = Size::new(1024., 700.);
    let _ = app.update(Message::WindowSize(size));
    let _ = app.update(Message::Inspector(InspectorTab::Assistant));
    let mut ui = Ui::new(size, false).await;
    let snapshot = ui.semantics(&app);
    let node = |id: &str| snapshot.nodes.iter().find(|node| node.id == id);
    for id in [
        "assistant-replace-selection",
        "assistant-edit-mode-review-first",
        "assistant-edit-mode-apply-automatically",
    ] {
        assert!(node(id).is_none(), "{id} is Codex only");
    }
    let send = node("assistant-send").expect("assistant-send");
    assert!(send.visible_bounds.is_some());
    let value = send.value.as_deref().unwrap_or_default();
    assert!(value.contains("local server"), "{value}");
    assert!(value.contains("No drawing data or images"), "{value}");
    assert!(!value.contains("Codex"), "{value}");

    app.assistant.connection = Connection::Unchecked;
    let enabled = |snapshot: &reshiki::accessibility::Snapshot, id: &str| {
        snapshot
            .nodes
            .iter()
            .find(|node| node.id == id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .enabled
    };
    let snapshot = ui.semantics(&app);
    assert!(enabled(&snapshot, "assistant.setup.test"));
    assert!(enabled(&snapshot, "assistant.setup.settings"));
    assert!(
        !snapshot
            .nodes
            .iter()
            .any(|node| node.id == "assistant.setup.sign-in")
    );
    app.assistant.preferences.local_url.clear();
    assert!(!enabled(&ui.semantics(&app), "assistant.setup.test"));
}
