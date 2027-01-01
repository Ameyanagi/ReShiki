//! Composer menus and the model, reasoning, service-tier and auto-apply preferences.

use super::{Action, Menu};
use crate::app::{App, Message};
use iced::Task;

/// What Settings shows of the assistant preferences.
pub(in crate::app) struct Choices<'a> {
    /// The account's models; empty until it connects.
    pub models: &'a [reshiki::assistant::codex::Model],
    /// The chosen model id; None uses the default.
    pub model: Option<&'a str>,
    /// The model in use, whose reasoning levels Settings lists.
    pub resolved: Option<&'a reshiki::assistant::codex::Model>,
    pub effort: Option<&'a str>,
    pub auto_apply: bool,
    /// Why the last save failed.
    pub save_error: Option<&'a str>,
    /// Whether the optional loopback Local provider is selected.
    pub local: bool,
    /// The loopback base URL for the Local provider.
    pub local_url: &'a str,
    /// Whether a connection check or request is running.
    pub busy: bool,
    /// Latest Local connection check feedback `(message, is_error)` while applicable.
    pub local_connection: Option<(&'a str, bool)>,
}

impl App {
    pub(in crate::app) fn assistant_choices(&self) -> Choices<'_> {
        let state = &self.assistant;
        let resolved = state.model();
        Choices {
            models: state.account.as_ref().map_or(&[], |a| &a.models),
            model: state.preferences.chosen_model(),
            resolved,
            effort: (!state.preferences.local)
                .then_some(resolved)
                .flatten()
                .map(|model| state.preferences.effort(model)),
            auto_apply: state.preferences.auto_apply,
            save_error: state.preferences_error.as_deref(),
            local: state.preferences.local,
            local_url: &state.preferences.local_url,
            busy: state.busy,
            local_connection: state
                .preferences
                .local
                .then(|| {
                    state
                        .local_connection
                        .as_ref()
                        .map(|(message, is_error)| (message.as_str(), *is_error))
                })
                .flatten(),
        }
    }

    /// Whether the provider, address, model, reasoning and Accept all edits are the defaults.
    pub(in crate::app) fn assistant_at_defaults(&self) -> bool {
        let defaults = reshiki::assistant::settings::Preferences::default();
        let p = &self.assistant.preferences;
        p.model.is_none()
            && p.efforts.is_empty()
            && !p.auto_apply
            && !p.local
            && p.local_url == defaults.local_url
            && p.local_model.is_none()
    }

    /// The default provider, local address, model and reasoning, without Accept all edits.
    pub(in crate::app) fn restore_assistant_defaults(&mut self) {
        let defaults = reshiki::assistant::settings::Preferences::default();
        self.assistant_set_local(false);
        let _ = self.assistant_auto_apply(false);
        self.assistant.preferences.model = None;
        self.assistant.preferences.local_model = None;
        self.assistant.preferences.local_url = defaults.local_url;
        self.assistant.preferences.efforts.clear();
        self.assistant.preferences.tiers.clear();
        self.assistant.local_connection = None;
        self.assistant.preferences_dirty = true;
        self.assistant.menu = None;
    }

    pub(super) fn assistant_set_local(&mut self, value: bool) {
        if self.assistant.preferences.local == value {
            return;
        }
        self.assistant.preferences.local = value;
        self.assistant.preferences_dirty = true;
        self.reset_provider_session();
        if value {
            self.assistant.replace = false;
        }
    }

    pub(super) fn assistant_set_local_url(&mut self, value: String) {
        if self.assistant.preferences.local_url == value {
            return;
        }
        self.assistant.preferences.local_url = value;
        self.assistant.preferences_dirty = true;
        self.assistant.local_connection = None;
        if self.assistant.preferences.local {
            self.reset_provider_session();
            self.assistant.replace = false;
        }
    }

    fn reset_provider_session(&mut self) {
        self.assistant_reset();
        self.assistant.input = iced::widget::text_editor::Content::new();
        self.assistant.account = None;
        self.assistant.connection = super::setup::Connection::Unchecked;
        self.assistant.local_connection = None;
        self.assistant.menu = None;
        self.assistant.search.clear();
        self.assistant.last_activity = None;
        self.assistant.elapsed = 0;
    }

    pub(super) fn assistant_auto_apply(&mut self, value: bool) -> Task<Message> {
        if !value {
            self.assistant.waiting_for_canvas_edit = false;
        }
        self.assistant.preferences.auto_apply = value;
        self.assistant.preferences_dirty = true;
        self.assistant.menu = None;
        if value
            && !self.assistant.preferences.local
            && !self.assistant.requires_apply
            && self.assistant_can_auto_apply()
            && !self.assistant.busy
        {
            let task = self.assistant_action(Action::Apply);
            self.assistant.waiting_apply_is_automatic = self.assistant.waiting_for_canvas_edit;
            return task;
        }
        Task::none()
    }
    pub(super) fn assistant_set_model(&mut self, value: Option<String>) {
        if self.assistant.preferences.local {
            self.assistant.preferences.local_model = value;
        } else {
            self.assistant.preferences.model = value;
        }
        self.assistant.preferences_dirty = true;
        self.assistant.menu = None;
    }
    pub(super) fn assistant_toggle_menu(&mut self, value: Option<Menu>) {
        if self.assistant.preferences.local
            && matches!(value, Some(Menu::Effort | Menu::Attachments))
        {
            self.assistant.menu = None;
            self.assistant.search.clear();
            return;
        }
        self.assistant.menu = if self.assistant.menu == value {
            None
        } else {
            value
        };
        self.assistant.search.clear();
    }
    pub(super) fn assistant_set_effort(&mut self, value: String) {
        if !self.assistant.preferences.local
            && let Some(id) = self.assistant.model().map(|m| m.id.clone())
        {
            self.assistant.preferences.efforts.insert(id, value);
            self.assistant.preferences_dirty = true;
        }
        self.assistant.menu = None;
    }
    pub(super) fn assistant_set_tier(&mut self, value: String) {
        if !self.assistant.preferences.local
            && let Some(id) = self.assistant.model().map(|m| m.id.clone())
        {
            self.assistant.preferences.tiers.insert(id, value);
            self.assistant.preferences_dirty = true;
        }
        self.assistant.menu = None;
    }
    pub(super) fn assistant_preferences_saved(&mut self, result: Result<(), String>) {
        self.assistant.preferences_saving = false;
        self.assistant.preferences_error = result
            .err()
            .map(|error| format!("Could not save assistant preferences: {error}"));
        if let Some(error) = &self.assistant.preferences_error {
            self.assistant.status = error.clone();
            self.assistant.error = true;
        }
    }
}
