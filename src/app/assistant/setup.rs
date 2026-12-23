//! Optional Assistant setup and a local, known-reference image exercise.
use super::{Action, card};
use crate::app::workspace::{accessible_command, muted_text};
use crate::app::{App, Message};
use iced::widget::{Row, column, container, row, text};
use iced::{Element, Length, Task};
use reshiki::{assistant::codex, document::Document, pictures::Picture};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Connection {
    #[default]
    Unchecked,
    Checking,
    SignInRequired,
    SignInCommandCopied,
    Failed(codex::ConnectionError),
    Ready,
    Cancelled,
}

impl Connection {
    pub(super) fn from_account(account: &codex::Account) -> Self {
        if account.connected {
            Self::Ready
        } else {
            Self::SignInRequired
        }
    }

    pub(super) fn from_error(error: codex::ConnectionError) -> Self {
        if error == codex::ConnectionError::Cancelled {
            Self::Cancelled
        } else {
            Self::Failed(error)
        }
    }

    fn copy(self, local: bool) -> SetupCopy {
        if local {
            // Local failures arrive as Unchecked with the error in the status line.
            let (title, detail) = match self {
                Self::Checking => (LOCAL_CHECKING_TITLE, CHECKING_DETAIL),
                Self::Ready => (LOCAL_READY_TITLE, READY_DETAIL),
                Self::Cancelled => (CANCELLED_TITLE, CANCELLED_DETAIL),
                _ => (LOCAL_UNCHECKED_TITLE, LOCAL_UNCHECKED_DETAIL),
            };
            return SetupCopy {
                title,
                detail: detail.into(),
                help: Help::Setup,
            };
        }
        let (title, detail, help) = match self {
            Self::Unchecked => (UNCHECKED_TITLE, UNCHECKED_DETAIL.into(), Help::Setup),
            Self::Checking => (CHECKING_TITLE, CHECKING_DETAIL.into(), Help::Setup),
            Self::SignInRequired => (SIGN_IN_TITLE, SIGN_IN_DETAIL.into(), Help::SignIn),
            Self::SignInCommandCopied => (
                SIGN_IN_TITLE,
                "Command copied. Run it in a terminal, then test the connection.".into(),
                Help::SignIn,
            ),
            Self::Failed(codex::ConnectionError::MissingInstallation) => {
                (INSTALL_TITLE, INSTALL_DETAIL.into(), Help::Install)
            }
            Self::Failed(error) => (FAILED_TITLE, error.to_string(), Help::Setup),
            Self::Ready => (READY_TITLE, READY_DETAIL.into(), Help::Setup),
            Self::Cancelled => (CANCELLED_TITLE, CANCELLED_DETAIL.into(), Help::Setup),
        };
        SetupCopy {
            title,
            detail,
            help,
        }
    }

    /// Whether `status` only repeats the problem this card already shows.
    pub(super) fn repeats(self, status: &str) -> bool {
        match self {
            Self::SignInRequired => status == SIGN_IN_STATUS,
            Self::Failed(error) => status == error.to_string(),
            _ => false,
        }
    }

    pub(super) fn cancel_check(&mut self) -> bool {
        let checking = *self == Self::Checking;
        if checking {
            *self = Self::Cancelled;
        }
        checking
    }
}

#[derive(Debug, Clone)]
struct SetupCopy {
    title: &'static str,
    detail: String,
    help: Help,
}

#[derive(Debug, Clone, Copy)]
pub enum Help {
    Setup,
    Install,
    SignIn,
}
impl Help {
    fn url(self) -> &'static str {
        match self {
            Self::Setup => "https://reshiki.com/guide/assistant-setup/",
            Self::Install => "https://learn.chatgpt.com/docs/cli",
            Self::SignIn => "https://learn.chatgpt.com/docs/auth",
        }
    }
}

const UNCHECKED_TITLE: &str = "Set up Assistant";
const UNCHECKED_DETAIL: &str = "Check whether Codex is installed and signed in.";
const CHECKING_TITLE: &str = "Checking Codex…";
const CHECKING_DETAIL: &str = "You can keep drawing while the connection is checked.";
pub(super) const SIGN_IN_STATUS: &str = "Run `codex login` to sign in, then reconnect.";
const SIGN_IN_TITLE: &str = "Sign in to Codex";
const SIGN_IN_DETAIL: &str = "Copy the command and run it in a terminal.";
const INSTALL_TITLE: &str = "Install Codex";
const INSTALL_DETAIL: &str = if cfg!(target_os = "windows") {
    "Install the native Windows app outside WSL, then test the connection."
} else {
    "Install the Codex command-line app, then test the connection."
};
const FAILED_TITLE: &str = "Connection needs attention";
const READY_TITLE: &str = "Connected to Codex";
const READY_DETAIL: &str = "You can send requests from this drawing.";
const CANCELLED_TITLE: &str = "Connection check canceled";
const CANCELLED_DETAIL: &str = "Test the connection again when ready.";
const LOCAL_UNCHECKED_TITLE: &str = "Connect a local server";
const LOCAL_UNCHECKED_DETAIL: &str = "Start an OpenAI-compatible server on this computer, set its loopback address in Settings, then test the connection.";
const LOCAL_CHECKING_TITLE: &str = "Checking local server…";
const LOCAL_READY_TITLE: &str = "Connected to local server";
const EXAMPLE_PROMPT: &str = concat!(
    "Reconstruct the attached image as an editable molecule. Preserve the visible atoms ",
    "and bonds; report any uncertainty. Do not add a title.",
);
const EXAMPLE_TITLE: &str = "Image exercise · ethanol";
const EXAMPLE_INSTRUCTIONS: &str = concat!(
    "1. Choose Send to reconstruct the attached image.\n2. Compare the editable draft ",
    "with this known reference: three heavy atoms (C–C–O), two single bonds, neutral, no ",
    "specified stereochemistry.\n3. Inspect or edit the draft, then choose Apply. The ",
    "exercise always waits for your Apply.",
);
const EXAMPLE_CAUTION: &str = concat!(
    "A completed generation or visual review does not prove chemical identity. Check ",
    "labels, bond orders and stereochemistry in your own images; unreadable or ambiguous ",
    "input needs your decision.",
);
const IMAGE_TRANSFER: &str = concat!(
    "Attached locally · Send uploads this image, request and drawing context through ",
    "Codex. Review also shares source and rendered drafts.",
);
const DRAWING_TRANSFER: &str = concat!(
    "Send shares the request, conversation and drawing context through Codex. Review ",
    "shares rendered drafts. Account access and usage limits apply; API-key usage has separate billing.",
);
/// Local mode sends the request and conversation text, nothing from the canvas.
pub(super) const LOCAL_TRANSFER: &str = concat!(
    "Send shares only your request and this conversation's text with the server at the ",
    "loopback address in Settings. No drawing data, selection or images leave ReShiki.",
);

/// A setup command; `primary` marks the card's next step.
fn setup_action<'a>(
    id: &'static str,
    label: &'static str,
    value: Action,
    primary: bool,
) -> reshiki::accessibility::Button<'a, Message> {
    let button = accessible_command(id, label, label).on_press(Message::Assistant(value));
    if primary {
        button.style(crate::appearance::primary)
    } else {
        button
    }
}

fn reference() -> Result<Document, String> {
    Document::from_json(include_bytes!("../../../assets/assistant/ethanol.rsk"))
}

impl App {
    pub(super) fn assistant_connection_failed(&mut self, error: codex::ConnectionError) {
        self.assistant.account = None;
        self.assistant.connection = Connection::from_error(error);
        self.assistant.status = error.to_string();
        self.assistant.error = error != codex::ConnectionError::Cancelled;
    }

    pub(super) fn assistant_setup_help(&mut self, help: Help) -> Task<Message> {
        Task::perform(
            reshiki::updates::open_url(help.url().into()),
            move |result| Message::Assistant(Action::SetupHelpOpened(help, result)),
        )
    }

    pub(super) fn assistant_setup_help_opened(&mut self, help: Help, result: Result<(), String>) {
        if result.is_err() {
            self.assistant.error = true;
            self.assistant.status = format!("Could not open the browser. Visit {}", help.url());
        }
    }

    pub(super) fn assistant_image_example(&mut self) {
        if self.assistant.busy || self.assistant.reading_image || self.assistant.draft.is_some() {
            return;
        }
        match Picture::import(include_bytes!("../../../assets/assistant/ethanol.png")) {
            Ok(image) => {
                self.assistant.menu = None;
                self.assistant.source_image = Some(image);
                self.assistant.input =
                    iced::widget::text_editor::Content::with_text(EXAMPLE_PROMPT);
                self.assistant.guided_example = true;
                self.assistant.requires_apply = true;
                self.assistant.example_reference = reference().ok();
                self.assistant.replace = false;
                self.assistant.status = "Example attached locally · Choose Send when ready".into();
                self.assistant.error = false;
                self.assistant.follow_chat = true;
            }
            Err(error) => {
                self.assistant.status = error;
                self.assistant.error = true;
            }
        }
    }

    pub(super) fn assistant_setup_card(&self) -> Element<'_, Message> {
        let local = self.assistant.preferences.local;
        let copy = self.assistant.connection.copy(local);
        let actions = if local {
            self.local_setup_actions()
        } else {
            self.setup_actions(&copy).into()
        };
        let url = &self.assistant.preferences.local_url;
        let content = column![
            text(copy.title).size(16),
            text(copy.detail).size(12).style(muted_text)
        ]
        .spacing(9)
        .width(Length::Fill)
        .push(local.then(|| {
            text(if url.trim().is_empty() {
                "No server address set".into()
            } else {
                format!("Server · {url}")
            })
            .size(11)
            .style(muted_text)
        }))
        .push(actions);
        container(content)
            .padding(12)
            .width(Length::Fill)
            .style(|theme| crate::appearance::container(theme, card()))
            .into()
    }

    fn setup_actions(&self, copy: &SetupCopy) -> Row<'_, Message> {
        let (id, label, action) = match self.assistant.connection {
            Connection::Checking => ("assistant.setup.cancel", "Cancel check", Action::Stop),
            Connection::SignInRequired => (
                "assistant.setup.sign-in",
                "Copy sign-in command",
                Action::CopySignInCommand,
            ),
            Connection::SignInCommandCopied => {
                ("assistant.setup.test", "Reconnect", Action::Connect)
            }
            _ => ("assistant.setup.test", "Test connection", Action::Connect),
        };
        let mut actions = row![setup_action(
            id,
            label,
            action,
            self.assistant.connection != Connection::Checking
        )]
        .spacing(8)
        .align_y(iced::Alignment::Center);
        if self.assistant.connection == Connection::SignInRequired {
            actions = actions.push(
                setup_action(
                    "assistant.setup.reconnect",
                    "Test connection",
                    Action::Connect,
                    false,
                )
                .style(iced::widget::button::text),
            );
        }
        if self.assistant.connection
            == Connection::Failed(codex::ConnectionError::MissingInstallation)
        {
            actions = actions.push(
                setup_action(
                    "assistant.setup.help",
                    "Install instructions",
                    Action::SetupHelp(copy.help),
                    false,
                )
                .style(iced::widget::button::text)
                .padding(0),
            );
        }
        actions
    }

    /// Local setup: test the address from Settings, or open Settings to change it.
    fn local_setup_actions(&self) -> Element<'_, Message> {
        let checking = self.assistant.connection == Connection::Checking;
        let first = if checking {
            setup_action(
                "assistant.setup.cancel",
                "Cancel check",
                Action::Stop,
                false,
            )
        } else {
            setup_action(
                "assistant.setup.test",
                "Test connection",
                Action::Connect,
                true,
            )
            .on_press_maybe(
                (!self.assistant.preferences.local_url.trim().is_empty())
                    .then_some(Message::Assistant(Action::Connect)),
            )
        };
        let settings = accessible_command(
            "assistant.setup.settings",
            "Open Assistant settings",
            "Server settings",
        )
        .style(iced::widget::button::text)
        .on_press(Message::Settings(crate::app::settings_page::Action::Open(
            Some(crate::app::settings_page::Section::Assistant),
        )));
        row![first, settings]
            .spacing(8)
            .align_y(iced::Alignment::Center)
            .wrap()
            .into()
    }

    pub(super) fn assistant_example_card(&self) -> Element<'_, Message> {
        let mut content = column![
            text(EXAMPLE_TITLE).size(14),
            text(EXAMPLE_INSTRUCTIONS).size(12),
        ]
        .spacing(8);
        if let Some(source) = &self.assistant.source_image
            && let Some(handle) = source.handle(false)
        {
            content = content.push(text("Attached source image").size(11)).push(
                iced::widget::image(handle)
                    .height(76)
                    .content_fit(iced::ContentFit::Contain),
            );
        }
        if let Some(reference) = &self.assistant.example_reference {
            content = content.push(text("Known reference graph").size(11)).push(
                crate::canvas::layered::canvas(crate::canvas::DrawingPreview(reference))
                    .width(Length::Fill)
                    .height(100),
            );
        }
        content = content.push(text(EXAMPLE_CAUTION).size(11).style(muted_text));
        container(content)
            .padding(12)
            .width(Length::Fill)
            .style(|theme| crate::appearance::container(theme, card()))
            .into()
    }

    pub(super) fn assistant_transfer_note(&self, summary: &'static str) -> Element<'_, Message> {
        let note = if self.assistant.preferences.local {
            LOCAL_TRANSFER
        } else if self.assistant.source_image.is_some() {
            IMAGE_TRANSFER
        } else {
            DRAWING_TRANSFER
        };
        crate::app::workspace::hover_hint(
            text(summary).size(11).style(muted_text),
            note,
            iced::widget::tooltip::Position::Top,
        )
        .into()
    }
}

#[cfg(test)]
mod tests;
