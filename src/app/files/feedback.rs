//! File results close to the drawing, with an action when the result can be used or retried.
#[cfg(not(target_arch = "wasm32"))]
use super::PathBuf;
use super::{Message, Task};
use crate::app::{App, figure_export::Prepared, workspace};
use iced::futures::{Stream, stream};
use iced::time::{Duration, Instant};
use iced::widget::{container, mouse_area, opaque, row, text};
use iced::{Alignment, Element, Length, Subscription};
use std::sync::Arc;

#[cfg(feature = "desktop-lite")]
pub(in crate::app) mod full;

#[derive(Clone, Debug)]
pub enum Action {
    Activate,
    Dismiss,
    Hover(bool),
    Expired(Instant),
    #[cfg(not(target_arch = "wasm32"))]
    Revealed(Result<(), String>),
    ExportWriteFailed(String, Arc<Prepared>),
    #[cfg(feature = "desktop-lite")]
    OpenInFull,
    #[cfg(feature = "desktop-lite")]
    FullOpened(full::Request, Result<(), full::Failure>),
}

pub(in crate::app) enum FollowUp {
    Open,
    #[cfg(not(target_arch = "wasm32"))]
    Reveal(PathBuf),
    ChooseFolder(Arc<Prepared>),
    #[cfg(feature = "desktop-lite")]
    SaveCopy(crate::app::document_tab::TabId),
    #[cfg(feature = "desktop-lite")]
    OpenInFull(PathBuf),
    #[cfg(feature = "desktop-lite")]
    InstallGuide,
}

pub(in crate::app) struct Feedback {
    text: String,
    lifetime: Lifetime,
    follow_up: Option<FollowUp>,
}

#[derive(Clone, Copy)]
enum Lifetime {
    Error,
    Expires(Instant),
    Paused(Duration),
}

impl Lifetime {
    fn deadline(self) -> Option<Instant> {
        match self {
            Self::Expires(when) => Some(when),
            _ => None,
        }
    }
}

fn expiration(when: &Instant) -> impl Stream<Item = Message> + use<> {
    let when = *when;
    stream::once(async move {
        let wait = when.saturating_duration_since(Instant::now());
        #[cfg(not(target_arch = "wasm32"))]
        tokio::time::sleep(wait).await;
        #[cfg(target_arch = "wasm32")]
        {
            let timer = js_sys::Promise::new(&mut |resolve, _| {
                if web_sys::window()
                    .and_then(|window| {
                        window
                            .set_timeout_with_callback_and_timeout_and_arguments_0(
                                &resolve,
                                wait.as_millis() as i32,
                            )
                            .ok()
                    })
                    .is_none()
                {
                    let _ = resolve.call0(&wasm_bindgen::JsValue::NULL);
                }
            });
            let _ = wasm_bindgen_futures::JsFuture::from(timer).await;
        }
        Message::FileFeedback(Action::Expired(when))
    })
}

impl App {
    pub(in crate::app) fn file_feedback(
        &mut self,
        text: String,
        error: bool,
        follow_up: Option<FollowUp>,
    ) {
        self.file_feedback = Some(Feedback {
            text,
            lifetime: if error {
                Lifetime::Error
            } else {
                Lifetime::Expires(Instant::now() + Duration::from_secs(8))
            },
            follow_up,
        });
    }

    pub(in crate::app) fn file_feedback_subscription(&self) -> Subscription<Message> {
        self.file_feedback
            .as_ref()
            .and_then(|feedback| feedback.lifetime.deadline())
            .map_or_else(Subscription::none, |when| {
                Subscription::run_with(when, expiration)
            })
    }

    pub(in crate::app) fn file_feedback_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Dismiss => self.file_feedback = None,
            Action::Hover(hovering) => {
                if let Some(feedback) = &mut self.file_feedback {
                    let now = Instant::now();
                    feedback.lifetime = match (feedback.lifetime, hovering) {
                        (Lifetime::Expires(when), true) => {
                            Lifetime::Paused(when.saturating_duration_since(now))
                        }
                        (Lifetime::Paused(remaining), false) => Lifetime::Expires(now + remaining),
                        (lifetime, _) => lifetime,
                    };
                }
            }
            Action::Expired(when) => {
                if self
                    .file_feedback
                    .as_ref()
                    .and_then(|feedback| feedback.lifetime.deadline())
                    == Some(when)
                {
                    self.file_feedback = None;
                }
            }
            Action::Activate => {
                if self.figure_exporting.is_some()
                    && self.file_feedback.as_ref().is_some_and(|feedback| {
                        matches!(feedback.follow_up, Some(FollowUp::ChooseFolder(_)))
                    })
                {
                    return Task::none();
                }
                match self
                    .file_feedback
                    .take()
                    .and_then(|feedback| feedback.follow_up)
                {
                    Some(FollowUp::Open) => return Task::done(Message::Open),
                    #[cfg(not(target_arch = "wasm32"))]
                    Some(FollowUp::Reveal(path)) => {
                        return Task::perform(super::reveal_file(path), |result| {
                            Message::FileFeedback(Action::Revealed(result))
                        });
                    }
                    Some(FollowUp::ChooseFolder(export)) => {
                        self.figure_exporting =
                            matches!(export.kind, crate::app::figure_export::Kind::Figure)
                                .then_some(export.origin);
                        return Arc::unwrap_or_clone(export).start();
                    }
                    #[cfg(feature = "desktop-lite")]
                    Some(FollowUp::SaveCopy(tab)) => return self.save_copy_for_full(tab),
                    #[cfg(feature = "desktop-lite")]
                    Some(FollowUp::OpenInFull(path)) => {
                        return full::open(full::Request {
                            path,
                            drawing: None,
                        });
                    }
                    #[cfg(feature = "desktop-lite")]
                    Some(FollowUp::InstallGuide) => return full::install_guide(),
                    None => {}
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::Revealed(Ok(())) => {}
            #[cfg(not(target_arch = "wasm32"))]
            Action::Revealed(Err(error)) => self.file_feedback(error, true, None),
            Action::ExportWriteFailed(error, export) => {
                if matches!(export.kind, crate::app::figure_export::Kind::Figure) {
                    self.figure_exporting = None;
                }
                self.file_export_failed(&error, Some(FollowUp::ChooseFolder(export)));
                self.status = error;
                self.error = true;
            }
            #[cfg(feature = "desktop-lite")]
            Action::OpenInFull => return self.open_in_full(),
            #[cfg(feature = "desktop-lite")]
            Action::FullOpened(request, result) => self.full_opened(request, result),
        }
        Task::none()
    }

    pub(in crate::app) fn file_export_failed(&mut self, error: &str, follow_up: Option<FollowUp>) {
        let summary = error.lines().next().unwrap_or(error);
        let message = if summary.starts_with("Could not export") {
            summary.to_owned()
        } else {
            format!("Could not export: {summary}")
        };
        self.file_feedback(message, true, follow_up);
    }

    pub(in crate::app) fn file_export_succeeded(&mut self, path: &std::path::Path) {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        #[cfg(not(target_arch = "wasm32"))]
        self.file_feedback(
            format!("Exported {name}"),
            false,
            Some(FollowUp::Reveal(path.into())),
        );
        #[cfg(target_arch = "wasm32")]
        self.file_feedback(format!("Downloaded {name}"), false, None);
    }

    pub(in crate::app) fn file_opened(&mut self, path: &std::path::Path) {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        #[cfg(not(target_arch = "wasm32"))]
        self.file_feedback(
            format!("Opened {name}"),
            false,
            Some(FollowUp::Reveal(path.into())),
        );
        #[cfg(target_arch = "wasm32")]
        self.file_feedback(format!("Opened {name}"), false, None);
    }

    pub(in crate::app) fn file_open_failed(&mut self, error: &str) {
        let summary = error.lines().next().unwrap_or(error);
        let message = if summary.starts_with("Could not open") {
            summary.to_owned()
        } else {
            format!("Could not open: {summary}")
        };
        self.file_feedback(message, true, Some(FollowUp::Open));
    }

    pub(in crate::app) fn clear_file_open_error(&mut self) {
        if self
            .file_feedback
            .as_ref()
            .is_some_and(|feedback| matches!(feedback.follow_up, Some(FollowUp::Open)))
        {
            self.file_feedback = None;
        }
    }

    pub(in crate::app) fn file_feedback_view(&self) -> Option<Element<'_, Message>> {
        let feedback = self.file_feedback.as_ref()?;
        let message = text(&feedback.text).size(13).width(Length::Fill);
        let error = matches!(feedback.lifetime, Lifetime::Error);
        let message = if error {
            message.style(workspace::error_text)
        } else {
            message
        };
        let label = feedback.follow_up.as_ref().map(|action| match action {
            FollowUp::Open => "Choose a file…",
            #[cfg(not(target_arch = "wasm32"))]
            FollowUp::Reveal(_) => super::SHOW_FILE,
            FollowUp::ChooseFolder(_) if cfg!(target_arch = "wasm32") => "Try download again",
            FollowUp::ChooseFolder(_) => "Choose folder…",
            #[cfg(feature = "desktop-lite")]
            FollowUp::SaveCopy(_) => super::SAVE_AS,
            #[cfg(feature = "desktop-lite")]
            FollowUp::OpenInFull(_) => full::OPEN,
            #[cfg(feature = "desktop-lite")]
            FollowUp::InstallGuide => "Install guide ↗",
        });
        let controls = row![message]
            .push(label.map(|label| {
                reshiki::accessibility::button("file-feedback-action", label, text(label).size(12))
                    .on_press(Message::FileFeedback(Action::Activate))
                    .padding([6, 10])
                    .style(crate::appearance::outline)
            }))
            .push(
                reshiki::accessibility::button(
                    "file-feedback-dismiss",
                    "Dismiss file result",
                    text("×").size(18),
                )
                .on_press(Message::FileFeedback(Action::Dismiss))
                .width(30)
                .height(30)
                .padding(0)
                .style(workspace::control(false)),
            )
            .spacing(8)
            .align_y(Alignment::Center);
        let card = opaque(
            container(controls)
                .id("file-feedback-toast")
                .width(Length::Fill)
                .max_width(440)
                .padding([8, 10])
                .style(workspace::panel),
        );
        let mut card = mouse_area(card);
        if !error {
            card = card
                .on_enter(Message::FileFeedback(Action::Hover(true)))
                .on_exit(Message::FileFeedback(Action::Hover(false)));
        }
        Some(
            container(card)
                .align_bottom(Length::Fill)
                .padding(14)
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::{StreamExt, poll};
    use std::pin::pin;

    #[test]
    fn only_lite_offers_to_open_in_full_reshiki() {
        let (app, _) = App::new();
        let offered = crate::app::command_palette::catalog::build(&app)
            .iter()
            .filter(|command| command.name == "Open in Full ReShiki")
            .count();
        assert_eq!(offered, usize::from(crate::branding::LITE));
    }

    #[tokio::test]
    async fn a_file_receipt_only_posts_one_update_at_expiration() {
        let future = Instant::now() + Duration::from_secs(8);
        let mut scheduled = pin!(expiration(&future));
        assert!(poll!(scheduled.next()).is_pending());

        let ready = Instant::now();
        let mut scheduled = pin!(expiration(&ready));
        assert!(matches!(
            scheduled.next().await,
            Some(Message::FileFeedback(Action::Expired(when))) if when == ready
        ));
        assert!(scheduled.next().await.is_none());
    }

    #[test]
    fn an_old_expiration_leaves_newer_feedback_in_place() {
        let (mut app, _) = App::new();
        app.file_feedback("Exported drawing.svg".into(), false, None);
        let expires = app
            .file_feedback
            .as_ref()
            .unwrap()
            .lifetime
            .deadline()
            .unwrap();
        app.file_feedback("Folder is read-only".into(), true, None);
        let _ = app.update(Message::FileFeedback(Action::Expired(expires)));
        let receipt = app.file_feedback.as_ref().unwrap();
        assert_eq!(receipt.text, "Folder is read-only");
        assert!(matches!(receipt.lifetime, Lifetime::Error));
    }

    #[tokio::test]
    async fn successful_cube_open_replaces_a_failed_open_receipt() {
        let (mut app, _) = App::new();
        app.file_open_failed("The previous file was unreadable");
        let contents = b"Density\nOne atom\n1 0 0 0\n2 1 0 0\n2 0 1 0\n2 0 0 1\n6 6 0 0 0\n1 .8 .7 .6 .5 .4 .3 .2\n";
        let opened =
            super::super::prepare_contents("density.cube".into(), Ok(contents.to_vec())).await;
        let _ = app.update(Message::FilePrepared(opened));
        assert!(!app.error, "{}", app.status);
        assert_eq!(
            app.file_feedback.as_ref().unwrap().text,
            "Opened density.cube"
        );
    }

    #[test]
    fn a_hovered_receipt_keeps_its_remaining_time() {
        let (mut app, _) = App::new();
        app.file_feedback("Exported drawing.svg".into(), false, None);
        let deadline = app
            .file_feedback
            .as_ref()
            .unwrap()
            .lifetime
            .deadline()
            .unwrap();
        let _ = app.update(Message::FileFeedback(Action::Hover(true)));
        let receipt = app.file_feedback.as_ref().unwrap();
        assert!(
            matches!(receipt.lifetime, Lifetime::Paused(remaining) if remaining > Duration::ZERO)
        );
        let _ = app.update(Message::FileFeedback(Action::Expired(deadline)));
        let _ = app.update(Message::FileFeedback(Action::Hover(false)));
        let resumed = app
            .file_feedback
            .as_ref()
            .unwrap()
            .lifetime
            .deadline()
            .unwrap();
        assert!(resumed >= deadline);
    }

    #[test]
    fn hovering_a_receipt_does_not_close_the_open_color_picker() {
        let (mut app, _) = App::new();
        app.tab.busy = false;
        let _ = app.update(Message::StyleMenu(crate::app::color_popover::Action::Color));
        assert!(app.style_menu.is_some());
        app.file_feedback("Exported drawing.svg".into(), false, None);
        for hovering in [true, false] {
            let _ = app.update(Message::FileFeedback(Action::Hover(hovering)));
            assert!(app.style_menu.is_some());
        }
    }

    #[tokio::test]
    async fn choosing_a_multiframe_file_clears_a_failed_open_receipt() {
        let (mut app, _) = App::new();
        app.file_open_failed("The previous file was unreadable");
        let contents = include_bytes!("../../../tests/fixtures/qc/cclib/example_MEP_trj.xyz");
        let opened = super::super::prepare_contents("path.xyz".into(), Ok(contents.to_vec())).await;
        let _ = app.update(Message::FilePrepared(opened));
        assert!(app.frames_import.is_some());
        assert!(app.file_feedback.is_none());
    }
}
