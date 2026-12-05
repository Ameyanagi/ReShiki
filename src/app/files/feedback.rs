//! File results close to the drawing, with an action when the result can be used or retried.
#[cfg(not(target_arch = "wasm32"))]
use super::PathBuf;
use super::{Message, Task};
use crate::app::{App, figure_export::Prepared, workspace};
use iced::futures::{Stream, stream};
use iced::time::{Duration, Instant};
use iced::widget::{container, opaque, row, text};
use iced::{Alignment, Element, Length, Subscription};
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum Action {
    Activate,
    Dismiss,
    Expired(Instant),
    #[cfg(not(target_arch = "wasm32"))]
    Revealed(Result<(), String>),
    ExportWriteFailed(String, Arc<Prepared>),
}

pub(in crate::app) enum FollowUp {
    Open,
    #[cfg(not(target_arch = "wasm32"))]
    Reveal(PathBuf),
    ChooseFolder(Arc<Prepared>),
}

pub(in crate::app) struct Feedback {
    text: String,
    expires: Option<Instant>,
    follow_up: Option<FollowUp>,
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
            expires: (!error).then(|| Instant::now() + Duration::from_secs(8)),
            follow_up,
        });
    }

    pub(in crate::app) fn file_feedback_subscription(&self) -> Subscription<Message> {
        self.file_feedback
            .as_ref()
            .and_then(|feedback| feedback.expires)
            .map_or_else(Subscription::none, |when| {
                Subscription::run_with(when, expiration)
            })
    }

    pub(in crate::app) fn file_feedback_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Dismiss => self.file_feedback = None,
            Action::Expired(when) => {
                if self
                    .file_feedback
                    .as_ref()
                    .and_then(|feedback| feedback.expires)
                    == Some(when)
                {
                    self.file_feedback = None;
                }
            }
            Action::Activate => {
                if self.figure_exporting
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
                            matches!(export.kind, crate::app::figure_export::Kind::Figure);
                        return Arc::unwrap_or_clone(export).start();
                    }
                    None => {}
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            Action::Revealed(Ok(())) => {}
            #[cfg(not(target_arch = "wasm32"))]
            Action::Revealed(Err(error)) => self.file_feedback(error, true, None),
            Action::ExportWriteFailed(error, export) => {
                if matches!(export.kind, crate::app::figure_export::Kind::Figure) {
                    self.figure_exporting = false;
                }
                self.file_export_failed(&error, Some(FollowUp::ChooseFolder(export)));
                self.status = error;
                self.error = true;
            }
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

    pub(in crate::app) fn file_feedback_view(&self) -> Option<Element<'_, Message>> {
        let feedback = self.file_feedback.as_ref()?;
        let message = text(&feedback.text).size(13).width(Length::Fill);
        let message = if feedback.expires.is_none() {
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
        Some(
            container(opaque(
                container(controls)
                    .width(440)
                    .padding([8, 10])
                    .style(workspace::panel),
            ))
            .align_bottom(Length::Fill)
            .padding(iced::Padding {
                left: 14.,
                bottom: 54.,
                ..Default::default()
            })
            .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::{StreamExt, poll};
    use std::pin::pin;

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
        let expires = app.file_feedback.as_ref().unwrap().expires.unwrap();
        app.file_feedback("Folder is read-only".into(), true, None);
        let _ = app.update(Message::FileFeedback(Action::Expired(expires)));
        let receipt = app.file_feedback.as_ref().unwrap();
        assert_eq!(receipt.text, "Folder is read-only");
        assert!(receipt.expires.is_none());
    }
}
