//! The scan's background job, one per document, canceled when dropped.
use crate::app::workspace::accessible_command;
use crate::app::xtb::results::View;
use crate::app::{App, Message};
use iced::futures::channel::mpsc;
use iced::widget::{column, row, text};
use iced::{Element, Task};
use reshiki::document::Document;
use reshiki::qcdata::walsh::MAX_SAMPLES;
use reshiki::qcdata::{TransitionStateContext, TransitionStateMapping};
use reshiki_xtb_jobs::wh::Scan;
use reshiki_xtb_worker::client::Cancel;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Progress(u64, usize, usize),
    Done(u64, Result<Arc<Scan>, String>),
    Cancel,
}

message_from!(Action, |action| Message::Xtb(crate::app::xtb::Action::Ts(
    super::super::Action::Scan(action)
)));

pub(in crate::app::xtb) struct Active {
    pub(super) serial: u64,
    /// The arrow's identity at launch: a result is current only while it still holds.
    identity: Option<(TransitionStateContext, TransitionStateMapping)>,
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

    /// Start a scan of the reaction as drawn, with the reviewed species charges.
    /// The drawing must already hold the map.
    pub(in crate::app::xtb) fn xtb_scan_begin(
        &mut self,
        arrow: u64,
        charges: Vec<(Vec<u64>, i32)>,
    ) -> Task<Message> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let cancel = Cancel::default();
        self.tab.xtb.scan = Some(Active {
            serial,
            identity: self.xtb_path_identity(arrow),
            epoch: self.tab.file_epoch,
            cancel: cancel.clone(),
            progress: (0, MAX_SAMPLES),
        });
        self.tab.xtb.palette.open = true;
        if self.tabs.temporary_depth == 0 {
            self.tab.xtb.palette.collapsed = false;
        }
        self.xtb_reveal_results_dock();
        self.status = "Following the path…".into();
        self.error = false;
        let (arrow, doc) = self.xtb_scan_input(arrow);
        // The scan runs GFN2-xTB; the review refuses other methods first.
        let solvent = self.xtb_level().solvent();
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
                            reshiki_xtb_jobs::wh::calculate_charged(
                                &exe,
                                &doc,
                                arrow,
                                &charges,
                                solvent,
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
        Task::run(events, Message::from)
    }

    /// The engine's reaction: a drawn A → [TS]‡ → B runs on a detached copy with its
    /// projected roles under the incoming arrow; any other reaction on the drawing as is.
    pub(super) fn xtb_scan_input(&self, arrow: u64) -> (u64, Document) {
        let doc = &self.tab.doc;
        if let Ok(step) = reshiki::reactions::Previews::new(doc).resolve(arrow)
            && step.transition_state.is_some()
            && let Ok(source) = reshiki::reactions::review::with_roles(doc, arrow)
        {
            return (step.reaction.arrow, source.into_owned());
        }
        (arrow, doc.clone())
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
                    self.status = "Path canceled".into();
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
                    Ok(scan) => self.xtb_scan_store(&scan, active.identity.clone()),
                    Err(error) => {
                        self.status = format!("Orbitals along the path failed: {error}");
                        self.error = true;
                    }
                }
            }
        }
        Task::none()
    }

    /// Attach the scan to the product as one Undo step and open its Path tab.
    /// The launch identity replaces the engine's own record so freshness reads both
    /// endpoints, the arrow and its map exactly as for a transition-state path.
    pub(in crate::app) fn xtb_scan_store(
        &mut self,
        scan: &Scan,
        identity: Option<(TransitionStateContext, TransitionStateMapping)>,
    ) {
        let mut doc = self.tab.doc.clone();
        let mut result = scan.result.clone();
        if let Some(search) = result
            .run
            .as_mut()
            .and_then(|r| r.transition_state.as_mut())
            && let Some((context, mapping)) = identity
        {
            search.context = Some(context);
            search.mapping = mapping;
        }
        if let Err(error) =
            reshiki::science::attach(&mut doc, &scan.launch, scan.frames.clone(), result)
        {
            self.status = format!("The path could not be stored: {error}");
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
        // The dock shows what the arrow opens on now: the scan, unless the reaction
        // changed while it ran and another path is current.
        let arrow = super::super::saved_search(&result).and_then(|s| s.arrow);
        if !(self.tab.xtb.palette.open || arrow.is_some() && self.xtb_selected_reaction() == arrow)
        {
            // A plain event: an untagged verdict would outlive its result.
            self.status = "Orbitals along the path finished".into();
            self.error = false;
            return;
        }
        let shown = arrow
            .and_then(|arrow| self.xtb_arrow_result(arrow))
            .unwrap_or_else(|| result.clone());
        if self.tabs.temporary_depth == 0 {
            self.tab.xtb.palette.collapsed = false;
        }
        // Open on Canonical, where the verdict and the light switch are.
        self.tab.xtb.orbital_diagram = Default::default();
        self.xtb_show_result(&shown);
        self.tab.xtb.palette.view = View::Path;
        if Arc::ptr_eq(&shown, &result) {
            self.xtb_path_headline(true);
        } else {
            self.status = "Path finished, but the reaction changed while it ran".into();
            self.error = false;
        }
    }

    /// The dock while a scan runs: what it is doing, and Cancel.
    pub(in crate::app::xtb) fn xtb_scan_progress(&self) -> Option<Element<'_, Message>> {
        let (done, total) = self.tab.xtb.scan.as_ref()?.progress;
        let status = if done < total {
            format!("Following the path · {done}/{total}")
        } else {
            "Following orbitals and mirror labels…".into()
        };
        Some(
            column![
                row![
                    // The text wraps first: Cancel keeps its whole label.
                    text(status).size(12).width(iced::Length::Fill),
                    accessible_command("xtb-scan-cancel", "Cancel following the path", "Cancel")
                        .on_press(Action::Cancel.into()),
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
