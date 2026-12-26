use super::{Modal, Owner, admitted, async_result};
use crate::app::{Message, accessibility, atom_text, gates, tabs, updates};
use crate::session::{Binding, Host};

#[test]
fn receipts_outside_the_matrix_preserve_predicates_and_wrapper_routing() {
    let binding = Binding::standalone("drawing.rsk".into(), Host::Office);
    // Historical raw predicate answers, including receipts handled before any modal gate.
    // Columns: atom text, preview, optimization, updates background.
    let mut cases = vec![
        (
            Message::Recovery(crate::app::recovery_manager::Action::Discovered(
                0,
                Ok(Default::default()),
            )),
            [false; 4],
        ),
        (
            Message::Recovery(crate::app::recovery_manager::Action::Loaded(
                0,
                Default::default(),
            )),
            [false; 4],
        ),
        (Message::Opened(None), [true; 4]),
        (Message::OfficePrepared(binding.clone(), None), [false; 4]),
        (
            Message::Updates(updates::Action::Checked(0, Err("failure".into()))),
            [true, false, true, false],
        ),
        (
            Message::Updates(updates::Action::Saved(Err("failure".into()))),
            [true, false, true, false],
        ),
        (
            Message::Updates(updates::Action::Prepared(Err("failure".into()))),
            [true, false, true, false],
        ),
        (
            Message::Updates(updates::Action::RecoveryCleared),
            [true, false, true, false],
        ),
        (
            Message::Updates(updates::Action::Restarted(Err("failure".into()))),
            [true, false, true, false],
        ),
        (
            Message::Updates(updates::Action::Opened(Err("failure".into()))),
            [true, false, true, false],
        ),
        (
            Message::Accessibility(accessibility::Action::Geometry(
                iced::window::Id::unique(),
                iced::Size::new(800., 600.),
                1.,
            )),
            [false; 4],
        ),
        (
            Message::Accessibility(accessibility::Action::Snapshot(0, 0, Default::default())),
            [false; 4],
        ),
        (
            Message::Accessibility(accessibility::Action::Installed(0, Err("failure".into()))),
            [false; 4],
        ),
        (
            Message::Accessibility(accessibility::Action::Published(0, Err("failure".into()))),
            [false; 4],
        ),
        (
            Message::Settings(crate::app::settings_page::Action::JournalStyleLoaded(
                Box::new(Ok(None)),
            )),
            [false; 4],
        ),
        (
            Message::Settings(crate::app::settings_page::Action::ColorThemeLoaded(
                Box::new(Ok(None)),
            )),
            [false; 4],
        ),
        (
            Message::Settings(crate::app::settings_page::Action::Preview(
                (
                    (crate::app::document_tab::TabId(0), 0, 0, 0),
                    [(reshiki::export::Background::Canvas, None); 2],
                ),
                Err("failure".into()),
            )),
            [false; 4],
        ),
        (
            Message::Settings(crate::app::settings_page::Action::CloseUps(
                (
                    (crate::app::document_tab::TabId(0), 0, 0, 0),
                    reshiki::canvas_theme::CanvasTheme::Light,
                ),
                Err("failure".into()),
            )),
            [false; 4],
        ),
    ];
    #[cfg(any(windows, target_os = "linux"))]
    cases.extend([
        (
            Message::Desktop(crate::app::desktop::Action::Ready),
            [false; 4],
        ),
        (
            Message::Desktop(crate::app::desktop::Action::Finished),
            [false; 4],
        ),
        (
            Message::Desktop(crate::app::desktop::Action::Office(binding, None)),
            [false; 4],
        ),
    ]);
    #[cfg(target_os = "macos")]
    cases.push((
        Message::MacFiles(crate::app::macos_files::Action::Open(Err("failure".into()))),
        [false; 4],
    ));
    for (message, expected) in cases {
        assert_eq!(async_result(&message), Some(Owner::App), "{message:?}");
        assert!(!tabs::document_result(&message), "{message:?}");
        assert_eq!(atom_text::background(&message), expected[0], "{message:?}");
        assert_eq!(
            gates::preview_passthrough(&message),
            expected[1],
            "{message:?}"
        );
        assert_eq!(updates::background(&message), expected[3], "{message:?}");
        for (modal, expected) in [
            Modal::AtomText,
            Modal::Preview,
            Modal::Optimization,
            Modal::UpdatesDialog,
        ]
        .into_iter()
        .zip(expected)
        {
            assert_eq!(
                admitted(modal, &message),
                expected,
                "{modal:?}: {message:?}"
            );
        }
    }

    for message in [
        Message::Tab(
            crate::app::document_tab::TabId(0),
            Box::new(Message::Pasted(None)),
        ),
        Message::Accessibility(accessibility::Action::Dispatch(
            0,
            Box::new(Message::Pasted(None)),
        )),
    ] {
        assert_eq!(async_result(&message), None, "{message:?}");
        assert!(!tabs::document_result(&message), "{message:?}");
    }
}

#[cfg(not(feature = "desktop-lite"))]
#[test]
fn assistant_help_completion_belongs_to_the_app() {
    let message = Message::Assistant(crate::app::assistant::Action::SetupHelpOpened(
        crate::app::assistant::Help::Setup,
        Ok(()),
    ));
    assert_eq!(async_result(&message), Some(Owner::App));
    assert!(!tabs::document_result(&message));
}

#[tokio::test]
async fn settings_imports_outlive_the_origin_tab_and_do_not_edit_the_new_one() {
    use crate::app::{App, settings_page::Action, tagged};
    use iced::{Task, futures::StreamExt};
    use reshiki::document_styles::Preset;

    let (mut app, _) = App::new();
    let origin = app.tab.id;
    let _ = app.close_active_tab();
    assert_ne!(app.tab.id, origin);
    app.updates.open = true;
    let original = app.tab.doc.clone();
    let theme = reshiki::theme_files::bundled().unwrap().remove(0);
    let style = Preset::Nature.style();
    for action in [
        Action::JournalStyleLoaded(Box::new(Ok(Some(style.clone())))),
        Action::ColorThemeLoaded(Box::new(Ok(Some(theme.clone())))),
    ] {
        let task = tagged(Task::done(Message::Settings(action)), origin);
        let mut stream = iced_runtime::task::into_stream(task).unwrap();
        let Some(iced_runtime::Action::Output(message)) = stream.next().await else {
            panic!("expected an import result");
        };
        let _ = app.update(message);
    }
    assert_eq!(app.tab.doc, original);
    app.updates.open = false;
    let _ = app.update(Message::New);
    assert_eq!(app.tab.doc.drawing_style, style);
    assert_eq!(app.tab.doc.custom_theme.as_ref().unwrap().id, theme.id);
}
