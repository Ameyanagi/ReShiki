//! The scan's background job: one at a time per document, canceled when dropped.
use crate::app::workspace::accessible_command;
use crate::app::xtb::results::View;
use crate::app::{App, Message};
use iced::futures::channel::mpsc;
use iced::widget::{column, row, text};
use iced::{Element, Task};
use reshiki::qcdata::walsh::MAX_SAMPLES;
use reshiki_xtb_jobs::wh::Scan;
use reshiki_xtb_worker::client::Cancel;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Progress(u64, usize, usize),
    Done(u64, Result<Arc<Scan>, String>),
    Cancel,
}

pub(crate) fn send(action: Action) -> Message {
    Message::Xtb(crate::app::xtb::Action::Ts(super::super::Action::Scan(
        action,
    )))
}

pub(in crate::app::xtb) struct Active {
    pub(super) serial: u64,
    epoch: u64,
    pub(super) cancel: Cancel,
    pub(super) progress: (usize, usize),
}

impl Drop for Active {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl App {
    pub(in crate::app::xtb) fn xtb_scan_running(&self) -> bool {
        self.tab.xtb.scan.is_some()
    }

    /// Start a scan of the reaction as drawn. The drawing must already hold the map.
    pub(in crate::app::xtb) fn xtb_scan_begin(&mut self, arrow: u64) -> Task<Message> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let cancel = Cancel::default();
        self.tab.xtb.scan = Some(Active {
            serial,
            epoch: self.tab.file_epoch,
            cancel: cancel.clone(),
            progress: (0, MAX_SAMPLES),
        });
        self.tab.xtb.palette.open = true;
        if self.tabs.temporary_depth == 0 {
            self.tab.xtb.palette.collapsed = false;
        }
        self.xtb_reveal_results_dock();
        self.status = "Scanning forming bonds…".into();
        self.error = false;
        let doc = self.tab.doc.clone();
        // Start only when iced polls the task (headless updates can discard it).
        let events = iced::futures::StreamExt::flatten(iced::futures::stream::once(async move {
            let (tx, rx) = mpsc::unbounded();
            let failed = tx.clone();
            let spawned = std::thread::Builder::new()
                .name("xtb-forming-bond-scan".into())
                .spawn(move || {
                    let scan = std::env::current_exe()
                        .map_err(|e| e.to_string())
                        .and_then(|exe| {
                            reshiki_xtb_jobs::wh::calculate(
                                &exe,
                                &doc,
                                arrow,
                                &cancel,
                                |done, total| {
                                    if tx
                                        .unbounded_send(Action::Progress(serial, done, total))
                                        .is_err()
                                    {
                                        cancel.cancel();
                                    }
                                },
                            )
                        })
                        .map(Arc::new);
                    let _ = tx.unbounded_send(Action::Done(serial, scan));
                });
            if let Err(e) = spawned {
                let _ = failed.unbounded_send(Action::Done(serial, Err(e.to_string())));
            }
            rx
        }));
        Task::run(events, send)
    }

    pub(in crate::app::xtb) fn xtb_scan_action(&mut self, action: Action) -> Task<Message> {
        match action {
            Action::Progress(serial, done, total) => {
                if let Some(active) = &mut self.tab.xtb.scan
                    && active.serial == serial
                {
                    active.progress = (done, total);
                }
            }
            Action::Cancel => {
                if self.tab.xtb.scan.take().is_some() {
                    self.status = "Scan canceled".into();
                    self.error = false;
                }
            }
            Action::Done(serial, scan) => {
                let Some(active) = self.tab.xtb.scan.take_if(|a| a.serial == serial) else {
                    return Task::none();
                };
                if active.epoch != self.tab.file_epoch {
                    return Task::none();
                }
                match scan {
                    Ok(scan) => self.xtb_scan_store(&scan),
                    Err(error) => {
                        self.status = format!("Scan failed: {error}");
                        self.error = true;
                    }
                }
            }
        }
        Task::none()
    }

    /// Attach the scan to the product as one Undo step and open its Path tab.
    pub(in crate::app) fn xtb_scan_store(&mut self, scan: &Scan) {
        let mut doc = self.tab.doc.clone();
        if let Err(error) = reshiki::science::attach(
            &mut doc,
            &scan.launch,
            scan.frames.clone(),
            scan.result.clone(),
        ) {
            self.status = format!("The scan could not be stored: {error}");
            self.error = true;
            return;
        }
        let before = std::mem::replace(&mut self.tab.doc, doc);
        self.changed(before);
        if self.error {
            return;
        }
        let Some(result) = self
            .tab
            .doc
            .science
            .results
            .last()
            .map(|s| s.result.clone())
        else {
            return;
        };
        if self.tabs.temporary_depth == 0 {
            self.tab.xtb.palette.collapsed = false;
        }
        self.xtb_show_result(&result);
        self.tab.xtb.palette.view = View::Path;
        self.status = super::super::orbital_diagram::Plot::of(&result)
            .map_or_else(|| "Scan complete".into(), |plot| plot.verdict_text(false));
        self.error = false;
    }

    /// The dock while a scan runs: what it is doing, and Cancel.
    pub(in crate::app::xtb) fn xtb_scan_progress(&self) -> Option<Element<'_, Message>> {
        let (done, total) = self.tab.xtb.scan.as_ref()?.progress;
        let status = if done < total {
            format!("Scanning forming bonds · geometry {done} of {total}")
        } else {
            "Following orbitals and mirror labels…".into()
        };
        Some(
            column![
                row![
                    text(status).size(12),
                    accessible_command("xtb-scan-cancel", "Cancel the scan", "Cancel")
                        .on_press(send(Action::Cancel)),
                ]
                .spacing(8)
                .align_y(iced::Alignment::Center),
                text("GFN2-xTB single points along a rigid path")
                    .size(11)
                    .style(crate::app::workspace::muted_text),
            ]
            .spacing(4)
            .into(),
        )
    }
}
