use super::*;
use reshiki::document::{Document, Point};
fn ready() -> App {
    let (mut app, _) = App::new();
    app.tab.busy = false;
    app.tab.doc = Document::default();
    app.tab.doc.add_atom("O", Point::default());
    app.tab.saved = app.tab.doc.clone();
    app
}
fn ticket(app: &App, serial: u64) -> Ticket {
    Ticket {
        serial,
        epoch: app.tab.file_epoch,
        revision: app.tab.revision,
    }
}

#[test]
fn background_and_closed_print_results_release_only_their_job() {
    for closed in [false, true] {
        for step in ["layout", "prepare", "finish"] {
            let mut app = ready();
            let id = app.tab.id;
            let ticket = ticket(&app, 1);
            app.printing.active = Some(1);
            if closed {
                let _ = app.close_active_tab();
            }
            let front = super::super::tabs::tests::Front::new(&mut app);
            let action = match step {
                "layout" => Action::InvalidSnapshot(ticket, "Printer unavailable".into()),
                "prepare" => Action::Prepared(ticket, Err("Printer unavailable".into())),
                _ => Action::Finished(ticket, Err("Printer unavailable".into())),
            };
            let _ = app.update(Message::Tab(id, Box::new(Message::Printing(action))));
            assert!(app.printing.active.is_none());
            front.assert_unchanged(&app);
            if !closed {
                assert!(
                    app.tabs.background[0]
                        .status
                        .contains("Printer unavailable")
                );
                assert!(app.tabs.background[0].error);
            }
        }
    }
}
#[test]
fn cancelled_failed_and_completed_prints_leave_drawing_selection_and_history_intact() {
    for outcome in [
        Ok(Outcome { completed: false }),
        Ok(Outcome { completed: true }),
        Err("Unavailable printer".into()),
    ] {
        let mut app = ready();
        let before = app.tab.doc.clone();
        app.tab.selected = app.tab.doc.all_ids();
        app.printing.active = Some(1);
        let ticket = ticket(&app, 1);
        let _ = app.update(Message::Printing(Action::Finished(ticket, outcome)));
        assert!(app.printing.active.is_none());
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.selected, before.all_ids());
        assert!(!app.dirty());
        assert!(!app.tab.history.can_undo());
    }
}
#[test]
fn late_print_results_do_not_overwrite_newer_edits_or_another_job() {
    let mut app = ready();
    let old = ticket(&app, 1);
    app.printing.active = Some(2);
    let _ = app.print_action(Action::Finished(old, Err("Old failure".into())));
    assert_eq!(app.printing.active, Some(2));
    for changed_file in [false, true] {
        let current = ticket(&app, 2);
        app.printing.active = Some(2);
        if changed_file {
            app.tab.file_epoch += 1;
        } else {
            app.tab.revision += 1;
        }
        app.status = "Newer editing status".into();
        let _ = app.print_action(Action::Finished(current, Ok(Outcome { completed: true })));
        assert!(app.printing.active.is_none());
        assert_eq!(app.status, "Newer editing status");
    }
}
#[test]
fn preparation_failures_release_the_job_and_duplicate_starts_do_not_replace_it() {
    let mut app = ready();
    app.printing.active = Some(1);
    let current = ticket(&app, 1);
    let _ = app.print_action(Action::Start(Scope::Document));
    assert_eq!(app.printing.active, Some(1));
    let _ = app.print_action(Action::Prepared(current, Err("Invalid snapshot".into())));
    assert!(app.printing.active.is_none());
    assert!(app.error);
    assert!(app.status.contains("Invalid snapshot"));
    assert!(!app.tab.history.can_undo());
}
#[cfg(target_os = "macos")]
#[test]
fn closing_the_print_panel_returns_focus_to_the_editor_window() {
    for outcome in [
        Ok(Outcome { completed: false }),
        Ok(Outcome { completed: true }),
        Err("Unavailable printer".into()),
    ] {
        let mut app = ready();
        app.printing.active = Some(1);
        let ticket = ticket(&app, 1);
        let task = app.print_action(Action::Finished(ticket, outcome.clone()));
        assert!(task.units() > 0, "{outcome:?}");
        // A result that no longer has a panel leaves the window alone.
        let task = app.print_action(Action::Finished(ticket, outcome));
        assert_eq!(task.units(), 0);
    }
    // No panel opened when preparing the print failed.
    let mut app = ready();
    app.printing.active = Some(1);
    let ticket = ticket(&app, 1);
    let task = app.print_action(Action::Prepared(ticket, Err("No printer".into())));
    assert_eq!(task.units(), 0);
}

#[test]
fn browser_and_desktop_status_messages_distinguish_dialog_request_from_completion() {
    assert_eq!(dialog_status(false), "Print dialog open");
    assert_eq!(dialog_status(true), "Opening browser print dialog…");
    assert_eq!(
        completion_status(Outcome { completed: true }, false),
        "Print operation completed"
    );
    assert_eq!(
        completion_status(Outcome { completed: false }, false),
        "Print canceled or not completed"
    );
    for completed in [false, true] {
        assert_eq!(
            completion_status(Outcome { completed }, true),
            "Browser print dialog requested"
        );
    }

    // Browser print handoff reports dialog requested without implying completion,
    // and blocked/failed handoffs release the job and report the error.
    for completed in [false, true] {
        let mut app = ready();
        let before = app.tab.doc.clone();
        app.tab.selected = app.tab.doc.all_ids();
        app.printing.active = Some(1);
        let current = ticket(&app, 1);
        app.finish_print_for(current, Ok(Outcome { completed }), true);
        assert!(app.printing.active.is_none());
        assert!(!app.error);
        assert_eq!(app.status, "Browser print dialog requested");
        assert_eq!(app.tab.doc, before);
        assert_eq!(app.tab.selected, before.all_ids());
        assert!(!app.dirty());
        assert!(!app.tab.history.can_undo());
    }

    let mut app = ready();
    let before = app.tab.doc.clone();
    app.tab.selected = app.tab.doc.all_ids();
    app.printing.active = Some(1);
    let current = ticket(&app, 1);
    app.finish_print_for(
        current,
        Err("Browser blocked the print dialog".into()),
        true,
    );
    assert!(app.printing.active.is_none());
    assert!(app.error);
    assert_eq!(
        app.status,
        "Could not print: Browser blocked the print dialog"
    );
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.selected, before.all_ids());
    assert!(!app.dirty());
    assert!(!app.tab.history.can_undo());

    // Stale browser completions still release the active job without clobbering newer edits.
    app.printing.active = Some(2);
    let stale = ticket(&app, 2);
    app.tab.revision += 1;
    app.status = "Newer browser edit".into();
    app.finish_print_for(stale, Ok(Outcome { completed: true }), true);
    assert!(app.printing.active.is_none());
    assert_eq!(app.status, "Newer browser edit");
}

#[test]
fn print_title_names_document_and_selection_scopes() {
    assert_eq!(print_title(None, Scope::Document), "Untitled drawing");
    assert_eq!(
        print_title(None, Scope::Selection),
        "Untitled drawing — Selection"
    );
    let path = std::path::Path::new("benzene.rsk");
    assert_eq!(print_title(Some(path), Scope::Document), "benzene");
    assert_eq!(
        print_title(Some(path), Scope::Selection),
        "benzene — Selection"
    );
}

#[tokio::test]
async fn document_and_selection_starts_validate_scope_and_gate_page_setup() {
    use iced::futures::StreamExt;
    if !reshiki::printing::available() {
        for scope in [Scope::Document, Scope::Selection] {
            let mut app = ready();
            let task = app.print_action(Action::Start(scope));
            assert_eq!(task.units(), 0);
            assert!(app.printing.active.is_none());
            assert_eq!(app.status, "Export a page PDF to print on this system");
        }
        return;
    }

    // Empty document refuses without opening Page setup.
    let mut app = ready();
    app.tab.doc = Document::default();
    let task = app.print_action(Action::Start(Scope::Document));
    assert_eq!(task.units(), 0);
    assert!(app.printing.active.is_none());
    assert!(app.error);
    assert_eq!(app.status, "There is nothing to print.");
    assert!(app.tab.pages.editor.is_none());

    // Empty selection refuses without opening Page setup.
    let mut app = ready();
    app.tab.selected.clear();
    let task = app.print_action(Action::Start(Scope::Selection));
    assert_eq!(task.units(), 0);
    assert!(app.printing.active.is_none());
    assert!(app.error);
    assert_eq!(app.status, "Select drawing objects to print.");
    assert!(app.tab.pages.editor.is_none());

    // Valid selection starts preparing without mutating drawing, selection or history.
    let mut app = ready();
    let before = app.tab.doc.clone();
    app.tab.selected = app.tab.doc.all_ids();
    let task = app.print_action(Action::Start(Scope::Selection));
    assert!(task.units() > 0);
    assert_eq!(app.printing.active, Some(1));
    assert!(!app.error);
    assert_eq!(app.status, "Preparing print preview…");
    assert_eq!(app.tab.doc, before);
    assert_eq!(app.tab.selected, before.all_ids());
    assert!(!app.dirty());
    assert!(!app.tab.history.can_undo());
    // A second print start while busy keeps the active ticket.
    let duplicate = app.print_action(Action::Start(Scope::Document));
    assert_eq!(duplicate.units(), 0);
    assert_eq!(app.printing.active, Some(1));
    assert_eq!(
        app.status,
        "A print dialog is already open or being prepared"
    );
    drop(task);

    // An oversized unpaged selection opens Page setup so the user can choose larger paper.
    let mut app = ready();
    app.tab.doc.add_atom("N", Point::new(5000., 0.));
    app.tab.selected = app.tab.doc.all_ids();
    let task = app.print_action(Action::Start(Scope::Selection));
    assert_eq!(app.status, "Preparing print preview…");
    assert!(!app.inspector_open || app.inspector_tab != super::super::InspectorTab::Pages);
    let mut stream = iced_runtime::task::into_stream(task).unwrap();
    while let Some(action) = stream.next().await {
        if let iced_runtime::Action::Output(Message::Printing(action)) = action {
            assert!(matches!(action, Action::InvalidSnapshot(..)));
            let _ = app.print_action(action);
        }
    }
    assert!(app.printing.active.is_none());
    assert!(app.error);
    assert!(app.inspector_open);
    assert_eq!(app.inspector_tab, super::super::InspectorTab::Pages);
    assert!(app.tab.pages.editor.is_some());
}

#[test]
fn old_print_layout_errors_leave_the_current_drawing_and_page_editor_alone() {
    let mut app = ready();
    let earlier = ticket(&app, 1);
    app.printing.active = Some(1);
    app.tab.revision += 1;
    app.status = "Edited drawing".into();
    let _ = app.print_action(Action::InvalidSnapshot(earlier, "Too large".into()));
    assert_eq!(app.status, "Edited drawing");
    assert!(app.printing.active.is_none());
    assert!(app.tab.pages.editor.is_none());

    let current = ticket(&app, 2);
    app.printing.active = Some(2);
    let _ = app.print_action(Action::InvalidSnapshot(earlier, "Too large".into()));
    assert_eq!(app.printing.active, Some(2));
    assert!(app.tab.pages.editor.is_none());
    app.discard_print_result(Action::InvalidSnapshot(current, "Too large".into()));
    assert!(app.printing.active.is_none());
}

#[test]
fn prepared_handoff_updates_status_for_current_ticket_and_ignores_stale_jobs() {
    let mut app = ready();
    let snapshot = reshiki::printing::snapshot(&app.tab.doc, &[], Scope::Document).unwrap();
    let prepared = reshiki::printing::prepare(snapshot, "Test".into()).unwrap();

    // A stale Prepared receipt neither schedules a dialog nor touches the active job.
    let old = ticket(&app, 1);
    app.printing.active = Some(2);
    app.status = "Preparing newer job…".into();
    let task = app.print_action(Action::Prepared(old, Ok(prepared.clone())));
    assert_eq!(task.units(), 0);
    assert_eq!(app.printing.active, Some(2));
    assert_eq!(app.status, "Preparing newer job…");

    // Current ticket hands off to show_dialog (dropped unpolled) and updates dialog status.
    let current = ticket(&app, 2);
    app.error = true;
    let task = app.print_action(Action::Prepared(current, Ok(prepared.clone())));
    assert!(task.units() > 0);
    assert_eq!(app.printing.active, Some(2));
    assert!(!app.error);
    assert_eq!(app.status, dialog_status(cfg!(target_arch = "wasm32")));
    drop(task);

    // If the drawing changed while preparing, handoff still proceeds without clobbering status.
    app.tab.revision += 1;
    app.status = "Edited while preparing".into();
    let task = app.print_action(Action::Prepared(current, Ok(prepared)));
    assert!(task.units() > 0);
    assert_eq!(app.printing.active, Some(2));
    assert_eq!(app.status, "Edited while preparing");
    drop(task);
}
