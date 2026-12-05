//! Independent, cancelable orbital jobs. Keep the path and barrier available during sampling.
use crate::app::{App, Message, workspace::accessible_command};
use iced::{
    Element, Task,
    futures::channel::mpsc,
    widget::{column, row, text},
};
use reshiki::qcdata::{
    CalcResult, Settings,
    walsh::{IboStatus, OrbitalCache, WalshDiagram},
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

struct Owner {
    cache: OrbitalCache,
    arrow: Option<u64>,
    /// Once attached, removal from the document wins over retained inspector copies.
    attached: bool,
}
struct Queued {
    owner: Owner,
    result: Arc<CalcResult>,
}
struct Active {
    serial: u64,
    owner: Owner,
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
    queue: VecDeque<Queued>,
    active: Option<Active>,
    error: Option<(OrbitalCache, String)>,
}

fn owns(result: &CalcResult, cache: &OrbitalCache) -> bool {
    super::irc::saved(result).is_some_and(|path| path.orbitals.shares(cache))
}

impl Jobs {
    /// Whether this path's orbitals are being computed or wait in the queue.
    pub(super) fn busy(&self, cache: &OrbitalCache) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.owner.cache.shares(cache))
            || self.queue.iter().any(|q| q.owner.cache.shares(cache))
    }

    /// Why this path's last orbital job failed.
    pub(super) fn error(&self, cache: &OrbitalCache) -> Option<&str> {
        self.error
            .as_ref()
            .filter(|(failed, _)| failed.shares(cache))
            .map(|(_, error)| error.as_str())
    }

    #[cfg(test)]
    pub(super) fn active_serial(&self) -> Option<u64> {
        self.active.as_ref().map(|a| a.serial)
    }

    pub(super) fn rerun(&mut self, arrow: u64) {
        self.queue.retain(|q| q.owner.arrow != Some(arrow));
        if let Some(a) = &self.active
            && a.owner.arrow == Some(arrow)
        {
            a.cancel.cancel();
        }
    }

    fn enqueue(
        &mut self,
        results: impl IntoIterator<Item = Arc<CalcResult>>,
        arrow: Option<u64>,
        science: &reshiki::science::Science,
    ) -> Task<Message> {
        for result in results {
            let Some(path) = super::irc::saved(&result) else {
                continue;
            };
            // Complete full data needs no job; older caches without localized orbitals rerun.
            if path.orbitals.get().is_some_and(|d| {
                d.has_coefficients()
                    && d.ibo_status() != IboStatus::NotRun
                    && d.symmetry.as_ref().is_none_or(|s| s.has_forming_weights())
            }) || self
                .active
                .as_ref()
                .is_some_and(|a| a.owner.cache.shares(&path.orbitals))
                || self
                    .queue
                    .iter()
                    .any(|q| q.owner.cache.shares(&path.orbitals))
            {
                continue;
            }
            let owner = Owner {
                attached: science
                    .results
                    .iter()
                    .any(|r| owns(&r.result, &path.orbitals)),
                arrow: arrow.or_else(|| super::saved_search(&result)?.arrow),
                cache: path.orbitals.clone(),
            };
            self.queue.push_back(Queued { owner, result });
        }
        self.next()
    }

    fn next(&mut self) -> Task<Message> {
        if self.active.is_some() {
            return Task::none();
        }
        let Some(Queued { result, owner }) = self.queue.pop_front() else {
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
            owner,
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
                        reshiki_xtb_jobs::walsh::calculate(
                            &exe,
                            super::irc::saved(&result).ok_or("This result has no IRC")?,
                            settings,
                            &search.forming_bonds,
                            &search.breaking_bonds,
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
    pub(super) fn xtb_queue_orbitals(
        &mut self,
        results: impl IntoIterator<Item = Arc<CalcResult>>,
        arrow: Option<u64>,
    ) -> Task<Message> {
        self.tab
            .xtb
            .walsh
            .enqueue(results, arrow, &self.tab.doc.science)
    }

    pub(in crate::app) fn xtb_reconcile_walsh(&mut self) {
        let xtb = &mut self.tab.xtb;
        if xtb.walsh.active.is_none() && xtb.walsh.queue.is_empty() {
            return;
        }
        let live = |owner: &mut Owner| {
            if self
                .tab
                .doc
                .science
                .results
                .iter()
                .any(|r| owns(&r.result, &owner.cache))
            {
                owner.attached = true;
                return true;
            }
            if owner.attached {
                return false;
            }
            if let Some(super::super::Outcome::Review(review)) = &xtb.outcome
                && (owns(&review.pending.result, &owner.cache)
                    || review
                        .ts
                        .iter()
                        .flat_map(|s| &s.extras.discovered_path)
                        .flat_map(|p| &p.segments)
                        .any(|s| owns(&s.ts, &owner.cache)))
            {
                return true;
            }
            xtb.scheme
                .iter()
                .chain(&xtb.single_path)
                .any(|s| s.owns_orbitals(&owner.cache))
        };
        xtb.walsh.queue.retain_mut(|q| live(&mut q.owner));
        if let Some(active) = &mut xtb.walsh.active
            && !live(&mut active.owner)
        {
            active.cancel.cancel();
        }
    }

    pub(super) fn xtb_walsh_action(&mut self, action: Action) -> Task<Message> {
        self.xtb_reconcile_walsh();
        let jobs = &mut self.tab.xtb.walsh;
        match action {
            Action::Compute(result) => {
                let task = self.xtb_queue_orbitals([result], None);
                self.xtb_reconcile_walsh();
                return task;
            }
            Action::Cancel(cache) => {
                jobs.queue.retain(|q| !q.owner.cache.shares(&cache));
                if let Some(active) = &jobs.active
                    && active.owner.cache.shares(&cache)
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
                                    .is_some_and(|p| active.owner.cache.shares(&p.orbitals))
                            })
                            .count();
                        let previous = active.owner.cache.get().map_or(0, |d| d.heap_bytes());
                        if science
                            .heap_bytes()
                            .saturating_sub(previous.saturating_mul(copies))
                            .saturating_add(diagram.heap_bytes().saturating_mul(copies))
                            > reshiki::science::MAX_SCIENCE_BYTES
                        {
                            return Err(
                                "Path orbitals exceed the document calculation storage limit"
                                    .into(),
                            );
                        }
                        active.owner.cache.publish(diagram);
                        if copies > 0 {
                            self.tab.doc.science.mark_orbitals_changed();
                            // An orbital publication changes the saved calculation, while
                            // in-flight chemistry and scheme reviews keep their revision.
                            self.tab.autosaved_revision = None;
                            self.tab.autosave.edited_draft();
                            self.tab.forget_unsaved();
                        }
                        Ok(())
                    });
                    match result {
                        Ok(()) => {
                            let relabel = self.xtb_relabel_shown();
                            return Task::batch([relabel, self.tab.xtb.walsh.next()]);
                        }
                        Err(error) => {
                            self.tab.xtb.walsh.error = Some((active.owner.cache.clone(), error));
                        }
                    }
                }
                return self.tab.xtb.walsh.next();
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
            && path.orbitals.shares(&active.owner.cache)
        {
            let (done, total) = active.progress;
            // Localization and character tracking follow the last single point.
            let status = if done < total {
                format!("Orbitals along the path {done}/{total}")
            } else {
                "Localizing and tracking orbitals…".into()
            };
            return Some(
                row![
                    text(status).size(12),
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
            .any(|q| q.owner.cache.shares(&path.orbitals))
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
        // The Localized view offers a rerun for older caches without localized orbitals.
        if path.orbitals.get().is_some_and(|d| {
            d.has_coefficients() && d.symmetry.as_ref().is_none_or(|s| s.has_forming_weights())
        }) {
            return None;
        }
        if !path.has_frames() && path.orbital_geometries.is_empty() {
            return path.orbitals.warning().map(|w| text(w).size(12).into());
        }
        let mut controls = column![].spacing(4);
        if let Some(warning) = path.orbitals.warning() {
            controls = controls.push(text(warning).size(12));
        }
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
    fn publication_after_save_marks_the_drawing_dirty_until_saved_again() {
        let (mut app, _) = super::super::tests::irc_profile::finished();
        app.tab.mark_saved(app.tab.doc.clone());
        let serial = app.tab.xtb.walsh.active.as_ref().unwrap().serial;
        let save_in_flight = app.tab.doc.clone();
        let chemistry_revision = app.tab.revision;
        app.tab.autosaved_revision = Some(chemistry_revision);
        let _ = app.xtb_walsh_action(Action::Done(
            serial,
            Ok(Arc::new(WalshDiagram::new(vec![]))),
        ));
        assert_eq!(app.tab.revision, chemistry_revision);
        assert!(app.tab.autosaved_revision.is_none());
        app.tab.mark_saved(save_in_flight);
        assert!(app.dirty());
        app.tab.mark_saved(app.tab.doc.clone());
        assert!(!app.dirty());
    }

    #[test]
    fn deleting_the_result_cancels_its_worker_and_rejects_a_late_message() {
        let (mut app, _) = super::super::tests::irc_profile::finished();
        let active = app.tab.xtb.walsh.active.as_ref().unwrap();
        let (id, cancel, cache) = (
            active.serial,
            active.cancel.clone(),
            active.owner.cache.clone(),
        );
        app.tab.doc.science.results.clear();
        app.drawing_revised(false);
        assert!(cancel.is_cancelled());
        let _ = app.xtb_walsh_action(Action::Done(id, Ok(Arc::new(WalshDiagram::new(vec![])))));
        assert!(cache.is_empty());
    }

    #[test]
    fn removing_a_queued_result_releases_its_payload_and_rerunning_cancels_the_active_job() {
        let (mut app, arrow) = super::super::tests::irc_profile::finished();
        let mut stored = app.tab.doc.science.results[0].clone();
        let r = Arc::make_mut(&mut stored.result);
        r.run
            .as_mut()
            .unwrap()
            .transition_state
            .as_mut()
            .unwrap()
            .irc
            .as_mut()
            .unwrap()
            .orbitals = OrbitalCache::default();
        let queued = Arc::downgrade(&stored.result);
        let result = stored.result.clone();
        app.tab.doc.science.results.push(stored);
        let _ = app.xtb_queue_orbitals([result], Some(arrow));
        assert_eq!(app.tab.xtb.walsh.queue.len(), 1);
        app.tab.doc.science.results.pop();
        app.drawing_revised(false);
        assert!(app.tab.xtb.walsh.queue.is_empty());
        assert!(queued.upgrade().is_none());
        let cancel = app.tab.xtb.walsh.active.as_ref().unwrap().cancel.clone();
        app.tab.xtb.walsh.rerun(arrow + 1);
        assert!(!cancel.is_cancelled());
        app.tab.xtb.walsh.rerun(arrow);
        assert!(cancel.is_cancelled());
    }

    #[test]
    fn completed_barrier_is_visible_during_orbital_work_and_late_jobs_cannot_overwrite_it() {
        let (mut app, _) = super::super::tests::irc_profile::finished();
        let result = app.tab.doc.science.results[0].result.clone();
        let active = app.tab.xtb.walsh.active.as_ref().unwrap();
        let serial = active.serial;
        let cache = super::super::irc::saved(&result).unwrap().orbitals.clone();
        assert!(active.owner.cache.shares(&cache));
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
