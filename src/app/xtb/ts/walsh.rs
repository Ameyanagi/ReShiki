//! Independent, cancelable orbital jobs. Keep the path and barrier available during sampling.
use crate::app::{App, Message, workspace::accessible_command};
use iced::{
    Element, Task,
    futures::channel::mpsc,
    widget::{column, row, text},
};
use reshiki::qcdata::{
    CalcResult, Settings,
    walsh::{OrbitalCache, WalshDiagram},
};
use reshiki_xtb_worker::client::Cancel;
use std::{collections::VecDeque, sync::Arc};

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Compute(Arc<CalcResult>),
    Cancel(OrbitalCache),
    Progress(u64, usize, usize),
    Done(u64, Result<Arc<WalshDiagram>, String>),
}

fn send(action: Action) -> Message {
    Message::Xtb(super::super::Action::Ts(super::Action::Walsh(action)))
}

struct Active {
    serial: u64,
    cache: OrbitalCache,
    cancel: Cancel,
    progress: (usize, usize),
}

impl Drop for Active {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[derive(Default)]
pub(in crate::app::xtb) struct Jobs {
    queue: VecDeque<Arc<CalcResult>>,
    active: Option<Active>,
    error: Option<(OrbitalCache, String)>,
}

impl Jobs {
    pub(super) fn enqueue(
        &mut self,
        results: impl IntoIterator<Item = Arc<CalcResult>>,
    ) -> Task<Message> {
        for result in results {
            let Some(path) = super::irc::saved(&result) else {
                continue;
            };
            if path.orbitals.get().is_some_and(|d| d.has_coefficients())
                || self
                    .active
                    .as_ref()
                    .is_some_and(|a| a.cache.shares(&path.orbitals))
                || self.queue.iter().any(|r| {
                    super::irc::saved(r).is_some_and(|p| p.orbitals.shares(&path.orbitals))
                })
            {
                continue;
            }
            self.queue.push_back(result);
        }
        self.next()
    }

    fn next(&mut self) -> Task<Message> {
        if self.active.is_some() {
            return Task::none();
        }
        let Some(result) = self.queue.pop_front() else {
            return Task::none();
        };
        let Some(path) = super::irc::saved(&result) else {
            return self.next();
        };
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let serial = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let cancel = Cancel::default();
        self.active = Some(Active {
            serial,
            cancel: cancel.clone(),
            cache: path.orbitals.clone(),
            progress: (0, path.orbital_sample_indices().len()),
        });
        self.error
            .take_if(|(cache, _)| cache.shares(&path.orbitals));
        // Start only when iced actually polls the task (headless updates can discard it).
        let events = iced::futures::StreamExt::flatten(iced::futures::stream::once(async move {
            let (tx, rx) = mpsc::unbounded();
            let failed = tx.clone();
            let spawned = std::thread::Builder::new()
                .name("xtb-path-orbitals".into())
                .spawn(move || {
                    let calculate = || {
                        let Settings::Xtb(settings) = &result.settings else {
                            return Err("This path requires xTB settings".into());
                        };
                        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                        let search = super::saved_search(&result)
                            .ok_or("Missing transition state details")?;
                        let changes: Vec<_> = search
                            .forming_bonds
                            .iter()
                            .chain(&search.breaking_bonds)
                            .copied()
                            .collect();
                        reshiki_xtb_jobs::walsh::calculate(
                            &exe,
                            super::irc::saved(&result).ok_or("This result has no IRC")?,
                            settings,
                            &changes,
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
                        .map(Arc::new)
                    };
                    let _ = tx.unbounded_send(Action::Done(serial, calculate()));
                });
            if let Err(e) = spawned {
                let _ = failed.unbounded_send(Action::Done(serial, Err(e.to_string())));
            }
            rx
        }));
        Task::run(events, send)
    }
}

impl App {
    pub(super) fn xtb_walsh_action(&mut self, action: Action) -> Task<Message> {
        let jobs = &mut self.tab.xtb.walsh;
        match action {
            Action::Compute(result) => return jobs.enqueue([result]),
            Action::Cancel(cache) => {
                jobs.queue
                    .retain(|r| !super::irc::saved(r).is_some_and(|p| p.orbitals.shares(&cache)));
                if let Some(active) = &jobs.active
                    && active.cache.shares(&cache)
                {
                    active.cancel.cancel();
                }
            }
            Action::Progress(id, done, total) => {
                if let Some(a) = &mut jobs.active
                    && a.serial == id
                {
                    a.progress = (done, total);
                }
            }
            Action::Done(id, result) => {
                let Some(active) = jobs.active.take_if(|a| a.serial == id) else {
                    return Task::none();
                };
                if !active.cancel.is_cancelled() {
                    let result = result.and_then(|diagram| {
                        let science = &self.tab.doc.science;
                        let copies = science
                            .results
                            .iter()
                            .filter(|r| {
                                super::irc::saved(&r.result)
                                    .is_some_and(|p| active.cache.shares(&p.orbitals))
                            })
                            .count();
                        if science
                            .heap_bytes()
                            .saturating_add(diagram.heap_bytes().saturating_mul(copies))
                            > reshiki::science::MAX_SCIENCE_BYTES
                        {
                            return Err(
                                "Path orbitals exceed the document calculation storage limit"
                                    .into(),
                            );
                        }
                        active.cache.publish(diagram);
                        Ok(())
                    });
                    if let Err(error) = result {
                        jobs.error = Some((active.cache.clone(), error));
                    }
                }
                return jobs.next();
            }
        }
        Task::none()
    }

    pub(in crate::app::xtb) fn xtb_walsh_controls(
        &self,
        result: &Arc<CalcResult>,
        id: String,
    ) -> Option<Element<'static, Message>> {
        let path = super::irc::saved(result)?;
        let jobs = &self.tab.xtb.walsh;
        if let Some(active) = &jobs.active
            && path.orbitals.shares(&active.cache)
        {
            let (done, total) = active.progress;
            return Some(
                row![
                    text(format!("Orbitals along the path {done}/{total}")).size(12),
                    accessible_command(id, "Cancel path orbitals", "Cancel")
                        .on_press(send(Action::Cancel(path.orbitals.clone())))
                ]
                .spacing(8)
                .into(),
            );
        }
        if jobs
            .queue
            .iter()
            .any(|r| super::irc::saved(r).is_some_and(|p| p.orbitals.shares(&path.orbitals)))
        {
            return Some(
                accessible_command(
                    id,
                    "Cancel queued path orbitals",
                    "Cancel queued path orbitals",
                )
                .on_press(send(Action::Cancel(path.orbitals.clone())))
                .into(),
            );
        }
        if path.orbitals.get().is_some_and(|d| d.has_coefficients())
            || (!path.has_frames() && path.orbital_geometries.is_empty())
        {
            return None;
        }
        let mut controls = column![].spacing(4);
        if let Some((cache, error)) = &jobs.error
            && path.orbitals.shares(cache)
        {
            controls = controls.push(text(error.clone()).size(12));
        }
        Some(
            controls
                .push(
                    accessible_command(id, "Compute path orbitals", "Compute path orbitals")
                        .on_press(send(Action::Compute(result.clone()))),
                )
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_barrier_is_visible_during_orbital_work_and_late_jobs_cannot_overwrite_it() {
        let (mut app, _) = super::super::tests::irc_profile::finished();
        let result = app.tab.doc.science.results[0].result.clone();
        let active = app.tab.xtb.walsh.active.as_ref().unwrap();
        let serial = active.serial;
        let cache = super::super::irc::saved(&result).unwrap().orbitals.clone();
        assert!(active.cache.shares(&cache));
        assert!(!app.xtb_running());
        let _ = app.xtb_walsh_action(Action::Progress(serial, 2, 3));
        assert_eq!(app.tab.xtb.walsh.active.as_ref().unwrap().progress, (2, 3));
        let _ = app.xtb_walsh_action(Action::Compute(result.clone()));
        assert!(app.tab.xtb.walsh.queue.is_empty());
        let _ = app.xtb_walsh_action(Action::Cancel(cache.clone()));
        let _ = app.xtb_walsh_action(Action::Done(serial, Err("canceled".into())));
        assert!(cache.is_empty());
        let _ = app.xtb_walsh_action(Action::Compute(result.clone()));
        let retry = app.tab.xtb.walsh.active.as_ref().unwrap().serial;
        assert_ne!(serial, retry);
        let _ = app.xtb_walsh_action(Action::Done(serial, Err("late".into())));
        assert_eq!(app.tab.xtb.walsh.active.as_ref().unwrap().serial, retry);
        app.begin_file_epoch();
        assert!(app.tab.xtb.walsh.active.is_none());
        assert!(Arc::ptr_eq(&result, &app.tab.doc.science.results[0].result));
    }
}
