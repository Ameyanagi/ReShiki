//! The assistant panel: conversation, activity, draft and result cards, composer and footer.
use super::{Action, ChatMessage, Draft, Menu, action, card, surface};
use crate::app::{App, Message, document_tab::TabId};
use crate::canvas::layered::canvas;
use iced::widget::{
    Space, button, column, container, mouse_area, opaque, row, scrollable, stack, text,
    text_editor, tooltip,
};
use iced::{Alignment, Border, Color, Element, Length};
use reshiki::assistant::{self, settings::effort_label};
use reshiki::document::Document;

const SEND_SHARING: &str =
    "Send shares your request, conversation, drawing data and attachments through Codex.";
const LOCAL_SEND_SHARING: &str = "Send shares your request and conversation text with the local server. No drawing data or images.";
const LOCAL_MODE: &str = "Text only · New drafts wait for you to insert them";

impl App {
    pub(in crate::app) fn assistant_panel(&self) -> Element<'_, Message> {
        let state = &self.assistant;
        if let Some(id) = state.tab.filter(|id| *id != self.tab.id) {
            return self.assistant_elsewhere(id);
        }
        let chat = self.assistant_chat();
        let header = panel_header(self.inspector_page_back_label().unwrap_or("Properties"));
        let footer = self.assistant_footer();
        let result_navigation = self.assistant_result_navigation();
        let base: Element<'_, Message> = container(
            column![
                header,
                scrollable(chat)
                    .id("assistant-chat")
                    .height(Length::Fill)
                    .direction(scrollable::Direction::Vertical(
                        scrollable::Scrollbar::new()
                            .width(3)
                            .scroller_width(3)
                            .spacing(3)
                    ))
                    .on_scroll(|v| Message::Assistant(Action::ChatScrolled {
                        follow: v.content_bounds().height <= v.bounds().height
                            || v.relative_offset().y >= 0.97,
                        offset: v.absolute_offset().y,
                    })),
                result_navigation,
                footer
            ]
            .spacing(9),
        )
        .padding(10)
        .height(Length::Fill)
        .into();
        // Always keep the chat at the same location in the widget tree.
        let layers = stack![base];
        let Some(menu) = state.menu else {
            return layers.into();
        };
        let popup = container(self.assistant_menu(menu))
            .padding(10)
            .width(340)
            .style(|theme| {
                let mut style = card();
                style.shadow = crate::appearance::surface_shadow(iced::Shadow {
                    color: Color::from_rgba8(25, 40, 36, 0.16),
                    offset: iced::Vector::new(0., 4.),
                    blur_radius: 18.,
                });
                crate::appearance::container(theme, style)
            });
        layers
            .push(
                mouse_area(
                    container(Space::new())
                        .width(Length::Fill)
                        .height(Length::Fill),
                )
                .on_press(Message::Assistant(Action::Menu(None))),
            )
            .push(
                container(opaque(popup))
                    .height(Length::Fill)
                    .align_y(Alignment::End)
                    .padding(iced::Padding {
                        top: 8.,
                        right: 14.,
                        bottom: 110.,
                        left: 14.,
                    }),
            )
            .into()
    }
    fn assistant_elsewhere(&self, id: TabId) -> Element<'_, Message> {
        let name = self.strip().find(|tab| tab.id == id).map(|tab| tab.name());
        column![
            panel_back(self.inspector_page_back_label().unwrap_or("Properties")),
            text(format!(
                "This conversation belongs to {}.",
                name.unwrap_or_else(|| "a closed drawing".into())
            ))
            .size(13),
            button(text("Go to drawing").size(12))
                .style(crate::appearance::primary)
                .on_press(Message::Tabs(super::super::tabs::Action::Select(id))),
            action("New conversation here", Action::Reset),
        ]
        .spacing(12)
        .padding(12)
        .into()
    }
    fn assistant_chat(&self) -> Element<'_, Message> {
        let state = &self.assistant;
        let mut chat = column![].spacing(12).padding([2, 2]).width(Length::Fill);
        if self.assistant_setup_shown() {
            chat = chat.push(self.assistant_setup_card());
        }
        if state.guided_example {
            chat = chat.push(self.assistant_example_card());
        }
        let local = state.preferences.local;
        if state.messages.is_empty()
            && state.connection == super::setup::Connection::Ready
            && !state.guided_example
        {
            chat = chat.push(Space::new().height(20));
            if self.tab.doc.all_ids().is_empty() {
                chat = chat.push(text("What would you like to draw?").size(19))
                    .push(text("Molecules, reactions, or a starting point for your next scheme.").size(13).style(super::super::workspace::muted_text))
                    .push(action("Draw a molecule", Action::SetPrompt("Draw caffeine.".into())).padding([4, 8]))
                    .push(action("Build a reaction", Action::SetPrompt("Draw the esterification of acetic acid with ethanol to ethyl acetate. Put H₂SO₄ and heat above the arrow.".into())).padding([4, 8]))
                    .push((!local).then(|| action("Try example image · ethanol", Action::ImageExample).padding([4, 8])));
            } else if local {
                chat = chat.push(text("What should I draw?").size(19));
            } else {
                chat = chat.push(text("What should change?").size(19));
            }
            chat = chat.push(
                text(if local {
                    "Drafts are previews until you insert them."
                } else {
                    "Changes stay editable and can be undone."
                })
                .size(11)
                .style(super::super::workspace::muted_text),
            );
        }
        let speaker = if local { "Local model" } else { "Codex" };
        for message in &state.messages {
            chat = chat.push(chat_message(message, speaker));
        }
        if !state.reply.is_empty() && state.busy {
            chat = chat.push(codex_reply(&state.reply, speaker));
        }
        if state.busy {
            chat = chat.push(self.assistant_activity_card());
        } else if state.draft.is_none()
            && let Some(doc) = &state.preview
        {
            chat = chat.push(self.assistant_retained_preview(doc));
        }
        if let Some(draft) = &state.draft {
            chat = chat.push(self.assistant_draft_card(draft));
        }
        if let Some((doc, report)) = &state.completed {
            chat = chat.push(self.assistant_completed_card(doc, report));
        }
        let repeated = self.assistant_setup_shown() && state.connection.repeats(&state.status);
        if state.error && !repeated {
            let error = if state.retry && state.status.contains("timed out") {
                if local {
                    "The local server timed out"
                } else {
                    "Codex timed out"
                }
            } else {
                &state.status
            };
            chat = chat.push(
                container(
                    row![
                        text(error)
                            .size(12)
                            .style(super::super::workspace::error_text)
                            .width(Length::Fill),
                        (!state.busy && state.retry).then(|| {
                            super::super::workspace::accessible_command(
                                "assistant-retry",
                                "Retry the last request",
                                "Retry",
                            )
                            .on_press(Message::Assistant(Action::Retry))
                        }),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding(9)
                .width(Length::Fill)
                .style(|theme| crate::appearance::container(theme, card())),
            );
        }
        if !local
            && !state.busy
            && !state.error
            && state.draft.is_none()
            && !self.tab.doc.all_ids().is_empty()
        {
            chat = chat.push(
                action(
                    if self.tab.selected.is_empty() {
                        "Improve drawing layout"
                    } else {
                        "Improve selected layout"
                    },
                    Action::Improve,
                )
                .padding([4, 8]),
            );
        }
        chat.into()
    }
    fn assistant_setup_shown(&self) -> bool {
        let state = &self.assistant;
        state.connection != super::setup::Connection::Ready
    }
    fn assistant_activity_card(&self) -> Element<'_, Message> {
        let state = &self.assistant;
        let seconds = state.started.map(|t| t.elapsed().as_secs()).unwrap_or(0);
        let hint = if state
            .last_activity
            .is_some_and(|t| t.elapsed().as_secs() >= 8)
        {
            "Waiting for the next step"
        } else {
            "You can keep drawing"
        };
        let mut activity = column![
            text(&state.status).size(13).width(Length::Fill),
            text(format!("Elapsed {seconds}s · {hint}"))
                .size(11)
                .wrapping(text::Wrapping::None)
                .style(super::super::workspace::muted_text),
        ]
        .spacing(10);
        if !state.running_model.is_empty() {
            activity = activity.push(
                text(&state.running_model)
                    .size(10)
                    .style(super::super::workspace::muted_text),
            );
        }
        if !state.plan.is_empty() {
            activity = activity.push(text(&state.plan).size(12));
        }
        if let Some((completed, total)) = state.structures {
            activity =
                activity.push(text(format!("{completed} of {total} structures prepared")).size(11));
            if total > 0 {
                activity = activity.push(
                    iced::widget::progress_bar(0. ..=total as f32, completed as f32).girth(3),
                );
            }
        }
        if let Some(doc) = &state.preview {
            activity = activity.push(self.assistant_preview_canvas(doc));
            activity = activity.push(
                text("Editable draft · Changes here stop generation and retain this preview.")
                    .size(11),
            );
            activity = activity.push(self.assistant_preview_controls(doc));
        }
        container(activity)
            .padding(12)
            .width(Length::Fill)
            .style(|theme| crate::appearance::container(theme, card()))
            .into()
    }
    fn assistant_retained_preview<'a>(&'a self, doc: &'a Document) -> Element<'a, Message> {
        container(column![
            text("Retained preview").size(12),
            self.assistant_preview_canvas(doc),
            text("Review did not finish. The completed preview is retained.").size(11)
        ])
        .padding(12)
        .style(|theme| crate::appearance::container(theme, card()))
        .into()
    }
    fn assistant_draft_card<'a>(&'a self, draft: &'a Draft) -> Element<'a, Message> {
        let state = &self.assistant;
        let local = state.preferences.local;
        let current = draft.epoch == self.tab.file_epoch
            && (draft.replace.is_empty() || draft.revision == self.tab.revision);
        let heading = if local {
            "Draft preview · Not checked"
        } else if draft.review.can_auto_apply() {
            "Quality checked"
        } else {
            "Draft · Review needed"
        };
        let effect = if local {
            "Insert adds these editable objects to your drawing"
        } else if draft.replace.is_empty() {
            "Adds editable objects to your drawing"
        } else {
            "Replaces the targeted objects; keeps the rest of your drawing"
        };
        let explanation = draft.proposal.explanation.trim();
        let mut proposal = column![
            reshiki::accessibility::status(
                "assistant-draft-status",
                heading,
                text(heading).size(13)
            ),
            reshiki::accessibility::image(
                "assistant-draft-preview",
                spoken(if explanation.is_empty() {
                    "Draft preview".into()
                } else {
                    format!("Draft preview: {explanation}")
                }),
                self.assistant_preview_canvas(&draft.fragment),
            ),
            reshiki::accessibility::static_text(
                "assistant-draft-effect",
                effect,
                text(effect)
                    .size(11)
                    .style(super::super::workspace::muted_text)
            )
        ]
        .spacing(10);
        for (i, change) in draft.review.changes.iter().enumerate() {
            proposal = proposal.push(review_text(
                format!("assistant-draft-change-{i}"),
                "",
                change,
                text(change).size(12),
            ));
        }
        proposal = proposal.push(review_text(
            "assistant-draft-summary".into(),
            "",
            &draft.review.summary,
            text(&draft.review.summary).size(12),
        ));
        for (i, issue) in draft.review.issues.iter().enumerate() {
            proposal = proposal.push(review_text(
                format!("assistant-draft-warning-{i}"),
                "Warning: ",
                issue,
                text(format!("• {issue}"))
                    .size(11)
                    .style(crate::appearance::text_color(Color::from_rgb8(151, 86, 24))),
            ));
        }
        for (i, note) in draft.review.notes.iter().enumerate() {
            proposal = proposal.push(review_text(
                format!("assistant-draft-note-{i}"),
                "",
                note,
                text(note)
                    .size(11)
                    .style(super::super::workspace::muted_text),
            ));
        }
        proposal = proposal.push(self.assistant_preview_controls(&draft.fragment));
        if !current {
            let changed = "Your drawing changed. Send a follow-up to refresh this proposal.";
            proposal = proposal.push(reshiki::accessibility::status(
                "assistant-draft-outdated",
                changed,
                text(changed).size(11),
            ));
        }
        let apply = if local { "Insert" } else { "Apply" };
        proposal = proposal.push(
            row![
                super::super::workspace::accessible_command("assistant-apply-draft", apply, apply)
                    .padding([7, 10])
                    .on_press_maybe(
                        (current && !state.busy).then_some(Message::Assistant(Action::Apply))
                    )
                    .style(crate::appearance::primary),
                (!local).then(|| {
                    super::super::workspace::accessible_command(
                        "assistant-improve-draft",
                        "Improve retained layout",
                        "Improve layout",
                    )
                    .on_press_maybe(
                        (current && !state.busy).then_some(Message::Assistant(Action::Improve)),
                    )
                }),
                super::super::workspace::accessible_command(
                    "assistant-discard-draft",
                    "Discard",
                    "Discard"
                )
                .padding([7, 10])
                .on_press_maybe((!state.busy).then_some(Message::Assistant(Action::Reject)))
            ]
            .spacing(6)
            .wrap(),
        );
        container(proposal)
            .padding(12)
            .style(|theme| crate::appearance::container(theme, card()))
            .into()
    }
    fn assistant_completed_card<'a>(
        &'a self,
        doc: &'a Document,
        report: &'a assistant::review::Report,
    ) -> Element<'a, Message> {
        let state = &self.assistant;
        let mut result = column![
            text(format!("Applied · Elapsed {}s", state.elapsed)).size(12),
            canvas(crate::canvas::DrawingPreview(doc))
                .width(Length::Fill)
                .height(180)
        ]
        .spacing(8);
        for change in &report.changes {
            result = result.push(text(change).size(12).width(Length::Fill));
        }
        result = result.push(text(&report.summary).size(12).width(Length::Fill));
        for issue in &report.issues {
            result = result.push(text(format!("• {issue}")).size(11).width(Length::Fill));
        }
        for note in &report.notes {
            result = result.push(
                text(note)
                    .size(11)
                    .width(Length::Fill)
                    .style(super::super::workspace::muted_text),
            );
        }
        container(result)
            .padding(12)
            .width(Length::Fill)
            .style(|theme| crate::appearance::container(theme, card()))
            .into()
    }
    fn assistant_footer(&self) -> Element<'_, Message> {
        let state = &self.assistant;
        let local = state.preferences.local;
        let connected = state.connection == super::setup::Connection::Ready;
        let composer = self.assistant_composer();
        let connection = connected.then(|| {
            super::super::workspace::hover_hint(
                action(if local { "● Local" } else { "● Codex" }, Action::Connect)
                    .on_press_maybe((!state.busy).then_some(Message::Assistant(Action::Connect))),
                if local {
                    format!(
                        "Connected to {} · Click to refresh models",
                        state.preferences.local_url
                    )
                } else {
                    "Connected · Click to refresh models".into()
                },
                tooltip::Position::Top,
            )
        });
        // Local servers have no reasoning levels or service tiers.
        let effort = (!local).then(|| {
            let effort = state
                .model()
                .map(|m| effort_label(state.preferences.effort(m)))
                .unwrap_or("Reasoning");
            action(format!("{effort} ⌄"), Action::Menu(Some(Menu::Effort))).padding([3, 4])
        });
        column![
            composer,
            row![connection, Space::new().width(Length::Fill), effort]
                .spacing(4)
                .align_y(Alignment::Center)
        ]
        .spacing(5)
        .into()
    }
    fn assistant_composer(&self) -> Element<'_, Message> {
        let state = &self.assistant;
        let local = state.preferences.local;
        let model_label = match state.model() {
            Some(model) => model.label.clone(),
            None => state.preferences.chosen_model().map_or_else(
                || {
                    if local {
                        super::menus::LOCAL_DEFAULT.into()
                    } else {
                        "GPT-6.2 Sol".into()
                    }
                },
                Into::into,
            ),
        };
        let editor = text_editor(&state.input)
            .id("assistant-input")
            .placeholder(if state.messages.is_empty() && local {
                "Describe a new molecule or reaction…"
            } else if state.messages.is_empty() {
                "Describe a molecule, or paste an image…"
            } else {
                "Ask for changes or another drawing…"
            })
            .on_action(|a| Message::Assistant(Action::Input(a)))
            .key_binding(|key| {
                if !matches!(key.status, text_editor::Status::Focused { .. }) {
                    return text_editor::Binding::from_key_press(key);
                }
                if key.key == iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape) {
                    // A bare Unfocus deliberately bubbles in Iced. Consume
                    // this field's Escape before the page's back shortcut.
                    Some(text_editor::Binding::Sequence(vec![text_editor::Binding::Unfocus]))
                } else if key.modifiers.command()
                    && key.key == iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter)
                {
                    Some(text_editor::Binding::Custom(Message::Assistant(
                        Action::Send,
                    )))
                } else if key.modifiers.command() && matches!(&key.key, iced::keyboard::Key::Character(c) if c.eq_ignore_ascii_case("v")) {
                    Some(text_editor::Binding::Custom(Message::Assistant(Action::Paste { image_only:false })))
                } else {
                    text_editor::Binding::from_key_press(key)
                }
            })
            .size(13)
            .height(112)
            .padding(4)
            .style(|theme, _| text_editor::Style {
                background: Color::TRANSPARENT.into(),
                border: Border::default(),
                placeholder: crate::appearance::muted(theme),
                value: crate::appearance::themed(theme, Color::from_rgb8(37, 46, 48)),
                selection: crate::appearance::themed(theme, Color::from_rgb8(198, 223, 215)),
            });
        let editor = reshiki::accessibility::editor(
            "assistant-input",
            "Assistant prompt",
            state.input.text(),
            editor,
            |value| Message::Assistant(Action::SetPrompt(value)),
        );
        let mut input = column![editor].spacing(8);
        if let Some(source) = &state.source_image
            && let Some(handle) = source.handle(false)
        {
            let width = (46. * source.width() as f32 / source.height() as f32).clamp(46., 160.);
            input = input.push(super::super::workspace::hover_hint(
                button(
                    iced::widget::image(handle)
                        .width(width)
                        .height(46)
                        .content_fit(iced::ContentFit::Contain),
                )
                .padding(3)
                .style(super::super::workspace::control(false))
                .on_press(Message::Assistant(Action::Menu(Some(Menu::Attachments)))),
                format!(
                    "Attached image · {} × {} · Click for options",
                    source.width(),
                    source.height()
                ),
                tooltip::Position::Top,
            ));
        }
        let submit = if state.busy {
            super::super::workspace::accessible_command("assistant-stop", "Stop", "■ Stop")
                .on_press(Message::Assistant(Action::Stop))
        } else {
            super::super::workspace::accessible_command("assistant-send", "Send", "Send")
                .value(if local {
                    LOCAL_SEND_SHARING
                } else {
                    SEND_SHARING
                })
                .style(if state.draft.is_some() {
                    crate::appearance::secondary
                } else {
                    crate::appearance::primary
                })
                .on_press_maybe(
                    ((state.connection == super::setup::Connection::Ready
                        && (!state.input.text().trim().is_empty()
                            || state.source_image.is_some()))
                        && !state.reading_image)
                        .then_some(Message::Assistant(Action::Send)),
                )
        };
        // Local mode sends text only.
        let attach = (!local).then(|| {
            super::super::workspace::hover_hint(
                action("＋", Action::Menu(Some(Menu::Attachments))).padding([5, 8]),
                "Attach or paste an image",
                tooltip::Position::Top,
            )
        });
        let review_required = state.guided_example || state.requires_apply;
        container(
            column![
                input,
                row![
                    attach,
                    action(format!("{model_label} ⌄"), Action::Menu(Some(Menu::Models)))
                        .padding([5, 3]),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
                (!local).then(|| {
                    row![
                        text("Scope").size(12),
                        super::super::workspace::accessible_checkbox(
                            "assistant-replace-selection",
                            "Replace selection",
                            state.replace,
                            Some(Message::Assistant(Action::Replace(!state.replace))),
                        ),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                }),
                row![
                    if local {
                        text(LOCAL_MODE)
                            .size(11)
                            .style(super::super::workspace::muted_text)
                            .width(Length::Fill)
                            .into()
                    } else {
                        super::edit_mode(
                            "assistant-edit-mode",
                            state.preferences.auto_apply,
                            review_required,
                        )
                    },
                    submit.padding([6, 4]),
                ]
                .spacing(3)
                .align_y(Alignment::Center)
                .wrap(),
                review_required.then(|| {
                    text("This example waits for Apply.")
                        .size(11)
                        .style(super::super::workspace::muted_text)
                }),
                self.assistant_transfer_note(if local {
                    LOCAL_SEND_SHARING
                } else {
                    SEND_SHARING
                }),
            ]
            .spacing(4),
        )
        .padding(8)
        .style(|theme| crate::appearance::container(theme, card()))
        .into()
    }
    fn assistant_result_navigation(&self) -> Element<'_, Message> {
        let state = &self.assistant;
        let has_result = state.draft.is_some() || state.completed.is_some();
        if !state.follow_chat && (has_result || state.busy || state.error) {
            let label = if state.busy {
                "Jump to activity"
            } else if has_result {
                "Jump to result"
            } else {
                "Jump to error"
            };
            super::super::workspace::accessible_command(
                "assistant-jump-to-latest",
                label,
                format!("↓ {label}"),
            )
            .padding([7, 10])
            .on_press(Message::Assistant(Action::JumpToResult))
            .width(Length::Fill)
            .into()
        } else {
            Space::new().height(0).into()
        }
    }
}
/// A name the native tree accepts: a longer one would drop every control.
fn spoken(mut name: String) -> String {
    const MAX: usize = 4096;
    if name.len() > MAX {
        name.truncate(name.floor_char_boundary(MAX - '…'.len_utf8()));
        name.push('…');
    }
    name
}
/// One line of the review, read by assistive technology. The model may leave it empty.
fn review_text<'a>(
    id: String,
    prefix: &str,
    line: &str,
    content: iced::widget::Text<'a>,
) -> Element<'a, Message> {
    if line.trim().is_empty() {
        return content.into();
    }
    reshiki::accessibility::static_text(id, spoken(format!("{prefix}{line}")), content)
}
fn chat_message<'a>(message: &'a ChatMessage, speaker: &'static str) -> Element<'a, Message> {
    let role = &message.role;
    if role == "You" {
        let mut content = column![text(&message.text).size(13).width(Length::Fill)].spacing(8);
        if let Some(source) = &message.image
            && let Some(handle) = source.handle(false)
        {
            content = content
                .push(
                    button(
                        iced::widget::image(handle)
                            .width(Length::Fill)
                            .height(140)
                            .content_fit(iced::ContentFit::Contain),
                    )
                    .padding(4)
                    .width(Length::Fill)
                    .style(super::super::workspace::control(false))
                    .on_press(Message::Assistant(Action::ViewImage(Some(source.clone())))),
                )
                .push(
                    text("Sent image · Click to enlarge")
                        .size(11)
                        .style(super::super::workspace::muted_text),
                );
        }
        container(content)
            .padding([10, 12])
            .width(Length::Fill)
            .style(|theme| {
                crate::appearance::container(theme, surface(Color::from_rgb8(234, 241, 239), 12.))
            })
            .into()
    } else if role == "ReShiki" {
        text(&message.text)
            .size(11)
            .style(super::super::workspace::muted_text)
            .into()
    } else {
        codex_reply(&message.text, speaker)
    }
}
// The model's reply column shared by finished replies and the reply streaming in.
fn codex_reply<'a>(reply: &'a str, speaker: &'static str) -> Element<'a, Message> {
    column![
        text(speaker)
            .size(11)
            .style(crate::appearance::text_color(Color::from_rgb8(
                17, 126, 108
            ))),
        text(reply).size(13).width(Length::Fill)
    ]
    .spacing(6)
    .into()
}

fn panel_back<'a>(previous: &str) -> Element<'a, Message> {
    super::super::workspace::hover_hint(
        reshiki::accessibility::button(
            "inspector-page-back",
            format!("Back to {previous}"),
            text("‹").size(18),
        )
        .padding([3, 8])
        .style(super::super::workspace::control(false))
        .on_press(Message::InspectorAction(
            super::super::inspector::Action::BackPage,
        )),
        "Back to inspector",
        tooltip::Position::Bottom,
    )
    .into()
}

fn panel_header<'a>(previous: &str) -> Element<'a, Message> {
    row![
        panel_back(previous),
        text("Assistant").size(16),
        Space::new().width(Length::Fill),
        super::super::workspace::hover_hint(
            reshiki::accessibility::button(
                "assistant-new-conversation",
                "New conversation",
                text("＋").size(12),
            )
            .padding([7, 10])
            .style(super::super::workspace::control(false))
            .on_press(Message::Assistant(Action::Reset)),
            "New conversation",
            tooltip::Position::Bottom
        ),
        super::super::workspace::hover_hint(
            reshiki::accessibility::button(
                "inspector-page-close",
                "Close Assistant",
                text("×").size(18),
            )
            .padding([3, 8])
            .style(super::super::workspace::control(false))
            .on_press(Message::InspectorAction(
                super::super::inspector::Action::BackPage
            )),
            "Close assistant",
            tooltip::Position::Bottom
        )
    ]
    .align_y(Alignment::Center)
    .into()
}
