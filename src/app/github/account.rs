//! The sign-in dialog: the code, large, copied already; click it to copy it
//! again. It closes by itself once GitHub approves.
use super::{Account, Action};
use crate::app::{
    App, Message,
    workspace::{control, muted_text},
};
use iced::widget::{column, container, row, text};
use iced::{Alignment, Element, Length};

fn button<'a>(
    id: &'static str,
    label: &'static str,
    action: Action,
) -> reshiki::accessibility::Button<'a, Message> {
    reshiki::accessibility::button(id, label, text(label).size(13))
        .padding([8, 14])
        .style(crate::appearance::primary)
        .on_press(Message::GitHub(action))
}

impl App {
    /// Focus on the button the user most likely wants next.
    pub(super) fn account_focus(&self) -> iced::Task<Message> {
        let id = match &self.github.account {
            Account::Waiting(_) => "github-open-device",
            Account::CodeExpired | Account::SignedOut(Some(_)) => "github-sign-in",
            _ => "github-close-sign-in",
        };
        iced::widget::operation::focus(id)
    }

    pub(super) fn account_view(&self) -> Element<'_, Message> {
        let close = reshiki::accessibility::button(
            "github-close-sign-in",
            "Close sign-in",
            text("×").size(20),
        )
        .width(32)
        .height(32)
        .padding(0)
        .style(control(false))
        .on_press(Message::GitHub(Action::Close));
        let header = row![
            text("Sign in to GitHub").size(18).width(Length::Fill),
            close
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        let (body, primary): (Element<'_, Message>, Option<_>) = match &self.github.account {
            Account::Waiting(code) => (
                column![
                    reshiki::accessibility::button(
                        "github-code",
                        format!("Code {}, copy again", code.user_code),
                        text(code.user_code.clone())
                            .size(34)
                            .font(iced::Font::MONOSPACE),
                    )
                    .padding([2, 6])
                    .style(iced::widget::button::text)
                    .on_press(Message::GitHub(Action::CopyCode)),
                    text("Copied. Paste it on GitHub.").size(13),
                ]
                .spacing(14)
                .align_x(Alignment::Start)
                .into(),
                Some(button(
                    "github-open-device",
                    "Open GitHub ↗",
                    Action::OpenVerification,
                )),
            ),
            Account::CodeExpired => (
                text("Code expired").size(13).into(),
                Some(button("github-sign-in", "Get a new code", Action::SignIn)),
            ),
            Account::SignedOut(Some(note)) => (
                text(note.clone()).size(13).into(),
                Some(button("github-sign-in", "Sign in…", Action::SignIn)),
            ),
            _ => (
                text("Asking GitHub for a code…")
                    .size(13)
                    .style(muted_text)
                    .into(),
                None,
            ),
        };
        column![header, body]
            .push(primary.map(|button| container(button).align_right(Length::Fill)))
            .spacing(14)
            .into()
    }
}
