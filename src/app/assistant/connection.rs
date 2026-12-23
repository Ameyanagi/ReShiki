//! Connecting to Codex or a loopback local server and loading its model catalog, guarded by the request serial.

use super::{Action, setup::Connection};
use crate::app::{App, Message};
use iced::Task;
use reshiki::assistant::{codex, local};

impl App {
    pub(super) fn assistant_connect(&mut self) -> Task<Message> {
        if self.assistant.busy {
            return Task::none();
        }
        self.assistant.serial = self.assistant.serial.wrapping_add(1);
        self.assistant.cancel = Default::default();
        self.assistant.busy = true;
        self.assistant.error = false;
        self.assistant.account = None;
        self.assistant.connection = Connection::Checking;
        self.assistant.started = Some(std::time::Instant::now());
        let serial = self.assistant.serial;
        let cancel = self.assistant.cancel.clone();
        if self.assistant.preferences.local {
            let status = "Connecting to local server…";
            self.assistant.retry = false;
            self.assistant.status = status.into();
            self.assistant.local_connection = Some((status.into(), false));
            let base = self.assistant.preferences.local_url.clone();
            Task::perform(local::connect(base, cancel), move |result| {
                Message::Assistant(Action::LocalConnected(serial, result))
            })
        } else {
            self.assistant.local_connection = None;
            self.assistant.status = "Connecting to Codex…".into();
            Task::perform(codex::connect(cancel), move |result| {
                Message::Assistant(Action::Connected(serial, result))
            })
        }
    }
    pub(super) fn assistant_connected(
        &mut self,
        serial: u64,
        result: Result<codex::Account, codex::ConnectionError>,
    ) -> Task<Message> {
        if serial != self.assistant.serial || self.assistant.preferences.local {
            return Task::none();
        }
        self.assistant.busy = false;
        self.assistant.started = None;
        match result {
            Ok(account) => {
                self.assistant.connection = Connection::from_account(&account);
                self.assistant.error = !account.connected;
                self.assistant.status = if account.connected {
                    "Connected to Codex".into()
                } else {
                    super::setup::SIGN_IN_STATUS.into()
                };
                self.assistant.account = Some(account);
            }
            Err(error) => self.assistant_connection_failed(error),
        }
        Task::none()
    }
    pub(super) fn assistant_local_connected(
        &mut self,
        serial: u64,
        result: Result<codex::Account, String>,
    ) -> Task<Message> {
        if serial != self.assistant.serial || !self.assistant.preferences.local {
            return Task::none();
        }
        self.assistant.busy = false;
        self.assistant.started = None;
        match result {
            Ok(account) if account.connected => {
                let status = "Connected to local server";
                self.assistant.connection = Connection::Ready;
                self.assistant.error = false;
                self.assistant.status = status.into();
                self.assistant.local_connection = Some((status.into(), false));
                self.assistant.account = Some(account);
            }
            Ok(_) => {
                let status = "Could not reach the local server. Check the server and URL.";
                self.assistant.account = None;
                self.assistant.connection = Connection::Unchecked;
                self.assistant.error = true;
                self.assistant.status = status.into();
                self.assistant.local_connection = Some((status.into(), true));
            }
            Err(error) => {
                self.assistant.account = None;
                self.assistant.connection = Connection::Unchecked;
                self.assistant.error = true;
                self.assistant.local_connection = Some((error.clone(), true));
                self.assistant.status = error;
            }
        }
        Task::none()
    }
}
