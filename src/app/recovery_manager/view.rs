use super::*;
use crate::app::{
    help::{Placement, modal},
    workspace::{control, muted_text},
};
use iced::widget::{Space, column, container, row, scrollable, text};
use iced::{Alignment, Border, Element, Length};

fn action(
    label: impl Into<String>,
    id: &'static str,
    action: Action,
    primary: bool,
    enabled: bool,
) -> Element<'static, Message> {
    let label = label.into();
    let cancel = matches!(action, Action::Close);
    reshiki::accessibility::button(id, label.clone(), text(label).size(12))
        .on_press_maybe(enabled.then_some(Message::Recovery(action)))
        .padding([6, 10])
        .style(move |theme, status| {
            if primary {
                crate::appearance::primary(theme, status)
            } else if cancel {
                iced::widget::button::text(theme, status)
            } else {
                crate::appearance::outline(theme, status)
            }
        })
        .into()
}

impl App {
    pub(in crate::app) fn recovery_notice(&self) -> Option<Element<'_, Message>> {
        if !self.recovery_banner_shown() {
            return None;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.agent.prompt().is_some() {
            return None;
        }
        let count = self.recovered.len();
        let newer = self.recovery_manager.newer;
        let mut messages = column![].spacing(4);
        if let Some(failure) = &self.recovery_manager.failure {
            messages = messages.push(text(failure).size(13).style(|theme: &iced::Theme| {
                iced::widget::text::Style {
                    color: Some(theme.palette().danger),
                }
            }));
        }
        if let Some(receipt) = &self.recovery_manager.restored {
            messages = messages.push(
                row![
                    text(receipt).size(13).width(Length::Fill),
                    reshiki::accessibility::button(
                        "recovery-receipt-dismiss",
                        "Dismiss recovery confirmation",
                        text("×").size(14),
                    )
                    .padding([5, 10])
                    .style(control(false))
                    .on_press(Message::Recovery(Action::DismissReceipt)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        if count > 0 {
            let busy = self.recovery_manager.pending.is_some();
            let status = if busy {
                "Restoring drawings…".to_owned()
            } else if count == 1 {
                "1 unsaved drawing from your last session".to_owned()
            } else {
                format!("{count} unsaved drawings from your last session")
            };
            messages = messages.push(
                row![
                    text(status).size(13).width(Length::Fill),
                    reshiki::accessibility::button(
                        "recovery-restore",
                        "Restore",
                        text("Restore").size(12),
                    )
                    .padding([5, 10])
                    .style(crate::appearance::primary)
                    .on_press_maybe((!busy).then_some(Message::Restore)),
                    action("Review…", "recovery-review", Action::Show, false, !busy),
                ]
                .push((self.recovery_manager.restored.is_none()).then(|| {
                    reshiki::accessibility::button(
                        "recovery-dismiss",
                        "Dismiss recovery offer",
                        text("Dismiss").size(12),
                    )
                    .padding([5, 10])
                    .style(control(false))
                    .on_press_maybe((!busy).then_some(Message::DismissRecovery))
                }))
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        if newer > 0 {
            let mut update = row![
                text(if newer == 1 {
                    "1 draft from a newer version. Update ReShiki to restore it.".into()
                } else {
                    format!("{newer} drafts from a newer version. Update ReShiki to restore them.")
                })
                .size(13)
                .width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center);
            #[cfg(not(target_arch = "wasm32"))]
            {
                update = update.push(action(
                    "Open folder",
                    "recovery-open-folder",
                    Action::OpenFolder,
                    false,
                    true,
                ));
            }
            if count == 0 && self.recovery_manager.restored.is_none() {
                update = update.push(
                    reshiki::accessibility::button(
                        "recovery-dismiss",
                        "Dismiss until the next launch",
                        text("Dismiss").size(12),
                    )
                    .padding([5, 10])
                    .style(control(false))
                    .on_press(Message::DismissRecovery),
                );
            }
            messages = messages.push(update);
        }
        Some(
            container(iced::widget::opaque(
                container(messages)
                    .padding([8, 12])
                    .width(Length::Fill)
                    .style(crate::app::workspace::panel),
            ))
            .padding([10, 12])
            .width(Length::Fill)
            .into(),
        )
    }

    pub(in crate::app) fn with_recovery_manager<'a>(
        &'a self,
        base: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let Some(dialog) = self.recovery_manager.dialog else {
            return iced::widget::stack![base].into();
        };
        let busy = self.recovery_manager.pending.is_some();
        let count = self.recovered.len();
        let header = |label: String| {
            row![
                text(label).size(18).width(Length::Fill),
                reshiki::accessibility::button(
                    "recovery-close",
                    "Close recovery",
                    text("×").size(20)
                )
                .width(32)
                .height(32)
                .padding(0)
                .style(control(false))
                .on_press_maybe((!busy).then_some(Message::Recovery(Action::Close))),
            ]
            .spacing(8)
            .align_y(Alignment::Center)
        };
        let content: Element<'a, Message> = match dialog {
            Dialog::Picker => {
                let mut drafts = column![].spacing(6);
                for (index, candidate) in self.recovered.iter().enumerate() {
                    let checked = self.recovery_manager.selected.contains(&candidate.path);
                    let check = container(text(if checked { "✓" } else { "" }).size(13))
                        .center_x(18)
                        .center_y(18)
                        .style(move |theme| container::Style {
                            border: Border {
                                color: crate::appearance::muted(theme),
                                width: 1.,
                                radius: 3.into(),
                            },
                            ..container::Style::default()
                        });
                    let detail = format!(
                        "{} · {} atoms · {}",
                        date(candidate.saved_at),
                        candidate.atoms,
                        age(candidate.saved_at, now())
                    );
                    let name = title(candidate);
                    let label = format!("{name} · {detail}");
                    let content = row![
                        check,
                        column![text(name).size(13), text(detail).size(11).style(muted_text)]
                            .spacing(3)
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center);
                    drafts =
                        drafts.push(
                            reshiki::accessibility::button(
                                format!("recovery-draft-{index}"),
                                label,
                                content,
                            )
                            .checked(checked)
                            .on_press_maybe((!busy).then_some(Message::Recovery(Action::Toggle(
                                candidate.path.clone(),
                            ))))
                            .padding(10)
                            .width(Length::Fill)
                            .style(control(checked)),
                        );
                }
                let mut buttons = row![
                    action(
                        "Discard all…",
                        "recovery-discard-all",
                        Action::Discard,
                        false,
                        count > 0 && !busy
                    ),
                    Space::new().width(Length::Fill),
                    action(
                        "Restore all",
                        "recovery-restore-all",
                        Action::RestoreAll,
                        false,
                        count > 0 && !busy
                    )
                ]
                .spacing(8);
                buttons = buttons.push(action(
                    "Restore selected",
                    "recovery-restore-selected",
                    Action::RestoreSelected,
                    true,
                    !self.recovery_manager.selected.is_empty() && !busy,
                ));
                column![
                    header(format!(
                        "Review {count} recovery {}",
                        plural(count, "draft", "drafts")
                    )),
                    text("Choose drawings to open as tabs. Save them to keep new copies.")
                        .size(12)
                        .style(muted_text),
                    self.recovery_manager
                        .failure
                        .as_ref()
                        .map(|failure| Element::from(text(failure).size(12)))
                        .unwrap_or_else(|| Space::new().into()),
                    if busy {
                        Element::from(text("Working with recovery drafts…").size(12))
                    } else {
                        Space::new().into()
                    },
                    scrollable(drafts).height(Length::Fill),
                    buttons,
                ]
                .spacing(12)
                .into()
            }
            Dialog::Discard => {
                let (question, consequence, label) = if cfg!(target_arch = "wasm32") {
                    (
                        format!(
                            "Permanently delete {count} recovery {}?",
                            plural(count, "draft", "drafts")
                        ),
                        "The browser has no Trash. These recovery copies cannot be restored after deletion. Saved drawing files are not changed.",
                        "Delete permanently".into(),
                    )
                } else {
                    (
                        format!(
                            "Move {count} recovery {} to the {BIN_NAME}?",
                            plural(count, "draft", "drafts")
                        ),
                        "These are the recovery copies offered at startup. Saved drawing files and drafts owned by running instances are not changed.",
                        format!("Move to {BIN_NAME}"),
                    )
                };
                column![
                    header(question),
                    text(consequence).size(13).style(muted_text),
                    if busy {
                        text("Discarding recovery drafts…").size(13).into()
                    } else {
                        Element::from(Space::new())
                    },
                    Space::new().height(Length::Fill),
                    row![
                        action(
                            "Cancel",
                            "recovery-discard-cancel",
                            Action::Close,
                            false,
                            !busy
                        ),
                        Space::new().width(Length::Fill),
                        action(
                            label,
                            "recovery-discard-confirm",
                            Action::ConfirmDiscard,
                            true,
                            !busy
                        )
                    ]
                    .spacing(8),
                ]
                .spacing(14)
                .into()
            }
        };
        modal(
            base,
            content,
            640.,
            if dialog == Dialog::Picker { 490. } else { 250. },
            Placement::Center,
            Message::Recovery(Action::Close),
        )
    }
}
