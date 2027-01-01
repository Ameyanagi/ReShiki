//! The request lifecycle: Send/Improve, completion, Stop and Reset. Serial, cancel, epoch and revision guard late results.

use super::{Action, Draft};
use crate::app::{App, Message};
use iced::Task;
use iced::widget::text_editor;
use reshiki::assistant::{self, DrawingSettings, Proposal, codex};
use serde_json::json;

impl App {
    pub(super) fn assistant_request(&mut self, improving: bool) -> Task<Message> {
        let local = self.assistant.preferences.local;
        if self.assistant.busy || self.assistant.reading_image {
            return Task::none();
        }
        if local && improving {
            return Task::none();
        }
        if local {
            if self.assistant.connection != super::setup::Connection::Ready {
                return Task::none();
            }
        } else if !matches!(
            self.assistant.connection,
            super::setup::Connection::Ready | super::setup::Connection::Unchecked
        ) {
            return Task::none();
        }
        let prompt = self.assistant.input.text().trim().to_string();
        let prompt = if improving && prompt.is_empty() {
            self.assistant.messages.iter().rev().find(|m| m.role == "You").map(|m| m.text.clone()).unwrap_or_else(|| "Improve this scheme’s spacing, alignment and captions while preserving all chemistry and structural detail.".into())
        } else if !local && prompt.is_empty() && self.assistant.source_image.is_some() {
            "Draw the molecular structures shown in the attached image as editable objects, preserving the depicted chemistry and arrangement.".into()
        } else {
            prompt
        };
        if prompt.is_empty() {
            return Task::none();
        }
        self.assistant.waiting_for_canvas_edit = false;
        if prompt.len() > 12_000 {
            self.assistant.error = true;
            self.assistant.status = "Please shorten your request to 12,000 characters".into();
            return Task::none();
        }
        if !local && !improving && self.assistant.replace && self.tab.selected.is_empty() {
            self.assistant.error = true;
            self.assistant.status = "Select the objects to replace first".into();
            return Task::none();
        }
        let context = if local {
            None
        } else {
            let context = if self.tab.selected.is_empty() {
                self.tab.doc.clone()
            } else {
                reshiki::editing::selection(&self.tab.doc, &self.tab.selected)
            };
            if context.atoms.len() > 1000 {
                self.assistant.error = true;
                self.assistant.status =
                    "Select a smaller part of the drawing to share with Codex".into();
                return Task::none();
            }
            Some(context)
        };
        self.assistant.tab = Some(self.tab.id);
        let settings = DrawingSettings {
            drawing_style: self.tab.doc.drawing_style.clone(),
            format: self.tab.caption_format.clone(),
            bond_length: self.tab.bond_drawing.length,
            // The field shows display colors; the canvas ink stays Ink.
            bond_color: super::super::graphics::parse_color(&self.tab.bond_color_input)
                .filter(|rgb| *rgb != self.tab.doc.canvas_theme.color([0; 3]))
                .map_or(
                    reshiki::palette::Color::Ink,
                    reshiki::palette::Color::Custom,
                ),
            arrow_style: self.tab.arrows.style.clone(),
            labels: self.tab.doc.atom_labels.clone(),
            dative_arrows: self.appearance.dative_arrows,
        };
        let request = if let Some(context) = context {
            json!({"request":prompt,"conversation":self.assistant.conversation(),"previous_proposal":self.assistant.draft.as_ref().map(|d|&d.proposal),"drawing_summary":{"atoms":context.atoms.len(),"bonds":context.bonds.len(),"arrows":context.arrows.len()},"selected_ids":self.tab.selected,"placement":if self.assistant.replace {"replace selected objects"} else {"add new drawing objects"},"style":{"name":self.tab.doc.drawing_style.name,"bond_length_pt":self.tab.bond_drawing.length * reshiki::style::DEFAULT.points_per_world(),"text":settings.format,"bond_color":settings.bond_color}}).to_string()
        } else {
            local_prompt(&self.assistant.conversation(), &prompt)
        };
        let seed = if improving {
            Some(if let Some(draft) = &self.assistant.draft {
                if draft.epoch != self.tab.file_epoch
                    || (!draft.replace.is_empty() && draft.revision != self.tab.revision)
                {
                    self.assistant.status =
                        "The drawing changed · Discard this draft and try again".into();
                    self.assistant.error = true;
                    return Task::none();
                }
                assistant::review::Outcome {
                    proposal: draft.proposal.clone(),
                    document: draft.fragment.clone(),
                    review: Default::default(),
                }
            } else {
                let ids = assistant::review::scope(&self.tab.doc, &self.tab.selected);
                let mut proposal = Proposal {
                    replace_ids: ids.clone(),
                    ..Default::default()
                };
                proposal.composition.preserve_details = true;
                assistant::review::Outcome {
                    proposal,
                    document: assistant::review::fragment(&self.tab.doc, &ids),
                    review: Default::default(),
                }
            })
        } else {
            None
        };
        if seed
            .as_ref()
            .is_some_and(|s| s.document.all_ids().is_empty())
        {
            self.assistant.status = "Draw or select a scheme to improve first".into();
            return Task::none();
        }
        let replace = if local {
            vec![]
        } else if improving {
            self.assistant
                .draft
                .as_ref()
                .map(|d| d.replace.clone())
                .unwrap_or_else(|| assistant::review::scope(&self.tab.doc, &self.tab.selected))
        } else if self.assistant.replace {
            self.tab
                .doc
                .expand_abbreviation_selection(&self.tab.selected)
        } else {
            vec![]
        };
        self.assistant.record(
            "You",
            if improving {
                format!("Improve layout: {prompt}")
            } else {
                prompt
            },
        );
        self.assistant.input = text_editor::Content::new();
        self.assistant.serial = self.assistant.serial.wrapping_add(1);
        self.assistant.cancel = Default::default();
        self.assistant.requires_apply = !local
            && (self.assistant.guided_example || (improving && self.assistant.requires_apply));
        self.assistant.busy = true;
        self.assistant.error = false;
        self.assistant.retry = false;
        self.assistant.status = if local {
            "Asking local model…".into()
        } else {
            "Preparing your scheme…".into()
        };
        self.assistant.completed = None;
        self.assistant.follow_chat = true;
        self.assistant.preview = seed.as_ref().map(|s| s.document.clone());
        self.assistant.draft = None;
        self.assistant.pending_proposal = seed.as_ref().map(|s| s.proposal.clone());
        self.assistant.plan.clear();
        self.assistant.preview_target = None;
        self.assistant.structures = None;
        self.assistant.preparation = None;
        self.assistant.checking = 0;
        self.assistant.last_activity = Some(std::time::Instant::now());
        self.assistant.pending_scope =
            Some((self.tab.file_epoch, self.tab.revision, replace.clone()));
        let (tx, rx) = tokio::sync::mpsc::channel(32);
        self.assistant.progress = Some(rx);
        let cancel = self.assistant.cancel.clone();
        let serial = self.assistant.serial;
        let revision = self.tab.revision;
        let epoch = self.tab.file_epoch;
        let preferences = self.assistant.preferences.clone();
        let local_url = preferences.local_url.clone();
        let source_image = (!local)
            .then(|| self.assistant.source_image.clone())
            .flatten();
        let shared =
            std::sync::Arc::new(std::sync::RwLock::new(assistant::canvas_tools::Snapshot {
                document: self.tab.doc.clone(),
                selected: self.tab.selected.clone(),
                revision,
                epoch,
            }));
        self.assistant.canvas = Some(shared.clone());
        let canvas = assistant::canvas_tools::CanvasTools {
            canvas: shared,
            settings: settings.clone(),
            replace: replace.clone(),
            epoch,
            revision,
        };
        self.assistant.reply.clear();
        self.assistant.running_model.clear();
        self.assistant.started = Some(std::time::Instant::now());
        self.assistant.menu = None;
        // Generation and visual review run independently of the editor’s chemistry stream.
        Task::batch([
            iced::widget::operation::snap_to_end("assistant-chat"),
            Task::perform(
                async move {
                    if local {
                        assistant::local::propose(
                            local_url,
                            request,
                            preferences,
                            cancel,
                            tx,
                            canvas,
                        )
                        .await
                    } else if let Some(seed) = seed {
                        codex::improve_with_image(
                            request,
                            preferences,
                            cancel,
                            tx,
                            canvas,
                            seed,
                            source_image,
                        )
                        .await
                    } else if let Some(image) = source_image {
                        codex::propose_image(request, preferences, cancel, tx, Some(canvas), image)
                            .await
                    } else {
                        codex::propose(request, preferences, cancel, tx, Some(canvas)).await
                    }
                },
                move |result| {
                    Message::Assistant(Action::Done {
                        serial,
                        epoch,
                        revision,
                        replace: replace.clone(),
                        result: Box::new(result),
                    })
                },
            ),
        ])
    }
    pub(super) fn assistant_done(
        &mut self,
        serial: u64,
        epoch: u64,
        revision: u64,
        replace: Vec<u64>,
        result: Box<Result<assistant::review::Outcome, String>>,
    ) -> Task<Message> {
        if serial != self.assistant.serial {
            return Task::none();
        }
        let scroll = self.assistant.follow_chat;
        self.assistant.busy = false;
        let progress = self.assistant.progress.take();
        let local = self.assistant.preferences.local;
        if local && let Some(progress) = progress {
            self.assistant_drain_local_catalog(progress);
        }
        self.assistant.reply.clear();
        self.assistant.elapsed = self
            .assistant
            .started
            .map(|t| t.elapsed().as_secs())
            .unwrap_or(0);
        self.assistant.started = None;
        match *result {
            Ok(assistant::review::Outcome {
                proposal,
                document: fragment,
                review,
            }) => {
                let replace = if local {
                    vec![]
                } else if proposal.replace_ids.is_empty() {
                    replace
                } else {
                    proposal.replace_ids.clone()
                };
                self.assistant.record(
                    if local { "Local model" } else { "Codex" },
                    proposal.explanation.clone(),
                );
                if !fragment.all_ids().is_empty() {
                    self.assistant.preview = None;
                    let checked = review.can_auto_apply();
                    self.assistant.draft = Some(Draft {
                        proposal,
                        fragment,
                        review,
                        revision,
                        epoch,
                        replace,
                    });
                    self.assistant.status = "Ready for review · Nothing has been applied".into();
                    if !local
                        && self.assistant.preferences.auto_apply
                        && !self.assistant.requires_apply
                    {
                        if self.assistant_can_auto_apply() {
                            let task = self.assistant_action(Action::Apply);
                            self.assistant.waiting_apply_is_automatic =
                                self.assistant.waiting_for_canvas_edit;
                            return task;
                        }
                        if checked {
                            self.assistant.status =
                                "Ready for review · It replaces objects outside the selection"
                                    .into();
                        }
                    }
                } else {
                    self.assistant.draft = None;
                    self.assistant.status = "Waiting for your reply".into();
                }
            }
            Err(error) => {
                self.assistant.retain_preview(&if local {
                    format!("Generation stopped: {error}")
                } else {
                    format!("Generation or review stopped: {error}")
                });
                self.assistant.status = error;
                self.assistant.error = true;
                self.assistant.retry = self
                    .assistant
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.role == "You")
                    .is_some_and(|m| !m.text.starts_with("Improve layout: "));
            }
        }
        super::chat_scroll(scroll)
    }
    pub(super) fn assistant_stop(&mut self) {
        let checking_connection = self.assistant.connection.cancel_check();
        self.assistant.image_serial = self.assistant.image_serial.wrapping_add(1);
        self.assistant.reading_image = false;
        self.assistant.waiting_for_canvas_edit = false;
        self.assistant.cancel.stop();
        self.assistant.serial = self.assistant.serial.wrapping_add(1);
        self.assistant.busy = false;
        self.assistant.progress = None;
        self.assistant.reply.clear();
        self.assistant.elapsed = self
            .assistant
            .started
            .map(|t| t.elapsed().as_secs())
            .unwrap_or(0);
        self.assistant.started = None;
        if checking_connection {
            let status = codex::ConnectionError::Cancelled.to_string();
            if self.assistant.preferences.local {
                self.assistant.local_connection = Some((status.clone(), false));
            }
            self.assistant.status = status;
            self.assistant.error = false;
            return;
        }
        self.assistant
            .retain_preview(if self.assistant.preferences.local {
                "Review the draft before inserting."
            } else {
                "Quality review has not finished. Review the draft before applying."
            });
        if self.assistant.draft.is_some() {
            self.assistant.status = "Stopped · Completed previews are retained".into();
            self.assistant.record(
                "ReShiki",
                "Stopped. Completed previews remain available below.".into(),
            );
        } else {
            self.assistant.status = "Stopped".into();
            self.assistant.record(
                "ReShiki",
                "Stopped before a preview was ready. Nothing was added to the drawing.".into(),
            );
        }
    }
    pub(super) fn assistant_reset(&mut self) {
        self.assistant.tab = None;
        self.assistant.canvas = None;
        self.assistant.pending_scope = None;
        self.assistant.pending_proposal = None;
        self.assistant.viewed_image = None;
        self.assistant.source_image = None;
        if self.assistant.connection.cancel_check() && self.assistant.preferences.local {
            self.assistant.local_connection = None;
        }
        self.assistant.image_serial = self.assistant.image_serial.wrapping_add(1);
        self.assistant.reading_image = false;
        self.assistant.waiting_for_canvas_edit = false;
        self.assistant.waiting_apply_is_automatic = false;
        self.assistant.cancel.stop();
        let serial = self.assistant.serial.wrapping_add(1);
        self.assistant.draft = None;
        self.assistant.clear_example();
        self.assistant.preview = None;
        self.assistant.preview_target = None;
        self.assistant.structures = None;
        self.assistant.preparation = None;
        self.assistant.checking = 0;
        self.assistant.plan.clear();
        self.assistant.completed = None;
        self.assistant.messages.clear();
        self.assistant.status.clear();
        self.assistant.error = false;
        self.assistant.retry = false;
        self.assistant.busy = false;
        self.assistant.serial = serial;
        self.assistant.progress = None;
        self.assistant.reply.clear();
        self.assistant.running_model.clear();
        self.assistant.started = None;
        self.assistant.chat_offset = 0.;
        self.assistant.follow_chat = true;
    }
}

pub(super) fn local_prompt(conversation: &[(&str, &str)], prompt: &str) -> String {
    if !conversation.iter().any(|(role, _)| *role == "Local model") {
        return prompt.to_owned();
    }
    let mut text = String::from("Conversation so far:\n");
    for (role, body) in conversation {
        if *role == "ReShiki" {
            continue;
        }
        text.push_str(role);
        text.push_str(": ");
        text.push_str(body);
        text.push('\n');
    }
    text.push_str("Current request:\n");
    text.push_str(prompt);
    text
}
