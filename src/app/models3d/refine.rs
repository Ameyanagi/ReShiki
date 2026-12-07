//! Drive a starting-geometry refinement and keep its progress attached to the model job.
use super::{Failure, Job, Key, force_field_caution, radical_subject};
use crate::app::{App, Message, xtb};
use iced::{Task, time::Instant};
use reshiki::{
    calculation_model::refine::Refinement,
    geometry::{Optimized, Prepared},
    models3d::Model3d,
};
use reshiki_xtb_worker::client::Cancel;

pub(super) struct Refining {
    refinement: Refinement,
    /// Step index and its energy in Hartree, when the optimizer reports one.
    last_step: Option<(usize, f64)>,
    started: Instant,
    status: String,
    _worker: Worker,
}

struct Worker {
    cancel: Cancel,
    _handle: iced::task::Handle,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Refining {
    fn seconds(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    fn line(&self, prepared: &Prepared) -> String {
        let method = self.refinement.method().label();
        let step = self.last_step.map_or(0, |(step, _)| step);
        let seconds = self.seconds();
        let line = format!("Refining the 3D start with {method} · step {step} · {seconds:.1} s");
        radical_subject(prepared.radicals())
            .map(|who| format!("{who} · {line}"))
            .unwrap_or(line)
    }
}

pub(super) fn subtitle(job: &Job) -> Option<String> {
    if let Some(refining) = &job.refining {
        Some(refining.line(&job.prepared))
    } else {
        job.rough
            .as_ref()
            .map(|rough| format!("Building a rough start · then {}", rough.method().label()))
    }
}

impl App {
    pub(super) fn start_model_refinement(
        &mut self,
        mut model_job: Job,
        model: Model3d,
        optimized: &Optimized,
    ) -> Task<Message> {
        let Some(refinement) =
            Refinement::new(&self.tab.doc, &model_job.prepared, model, optimized)
        else {
            self.record_model_failure(vec![], Failure::other("No atoms to refine"));
            return self.xtb_model_finished(model_job.key, None);
        };
        let job = refinement.job(self.xtb.settings.threads());
        let cancel = Cancel::default();
        let worker_cancel = cancel.clone();
        let key = model_job.key;
        use iced::futures::{StreamExt, stream};
        let events = stream::once(async move { xtb::run::start(job, worker_cancel) }).flatten();
        let (task, handle) = Task::run(events, move |event| {
            Message::Models3d(super::Action::Refined(key, event))
        })
        .abortable();
        let mut refining = Refining {
            refinement,
            last_step: None,
            started: Instant::now(),
            status: String::new(),
            _worker: Worker {
                cancel,
                _handle: handle.abort_on_drop(),
            },
        };
        let line = refining.line(&model_job.prepared);
        refining.status = format!("{line} · Esc cancels");
        self.status.clone_from(&refining.status);
        self.error = false;
        self.xtb_model_stage(key, line);
        model_job.refining = Some(refining);
        self.tab.model_job = Some(model_job);
        task
    }

    pub(super) fn model_refined(&mut self, key: Key, event: xtb::RunEvent) -> Task<Message> {
        let current = self.model_key();
        // An edit made the refinement obsolete: stop its worker now.
        if self
            .tab
            .model_job
            .take_if(|job| job.key == key && job.current != current)
            .is_some()
        {
            return self.xtb_model_finished(key, Some("Drawing changed"));
        }
        let Some(job) = self.tab.model_job.as_mut().filter(|job| job.key == key) else {
            return Task::none();
        };
        let Some(refining) = &mut job.refining else {
            return Task::none();
        };
        match event {
            xtb::RunEvent::Done(result) => {
                let Some(mut job) = self.tab.model_job.take() else {
                    return Task::none();
                };
                if let Err(reason) = self.model_job_applies(&job) {
                    return self.xtb_model_finished(key, Some(reason));
                }
                let Some(refining) = job.refining.take() else {
                    return Task::none();
                };
                let applied = self.finish_model_refinement(&job, refining, result);
                return Task::batch([applied, self.xtb_model_finished(key, None)]);
            }
            xtb::RunEvent::Steps {
                first, energies, ..
            } => {
                if let Some(&energy) = energies.last() {
                    refining.last_step = Some((first + energies.len() - 1, energy));
                }
            }
            xtb::RunEvent::Hessian => return Task::none(),
            xtb::RunEvent::Tick => {}
        }
        let line = refining.line(&job.prepared);
        if self.status == refining.status {
            refining.status = format!("{line} · Esc cancels");
            self.status.clone_from(&refining.status);
            self.error = false;
        }
        self.xtb_model_stage(key, line);
        Task::none()
    }

    fn finish_model_refinement(
        &mut self,
        job: &Job,
        refining: Refining,
        result: Result<std::sync::Arc<xtb::run::Report>, reshiki_xtb_jobs::Failure>,
    ) -> Task<Message> {
        let refined = match refining.refinement.finish(
            &self.tab.doc,
            &job.prepared,
            job.rough.as_ref(),
            result.as_deref(),
            refining.started,
        ) {
            Ok(refined) => refined,
            Err(rejected) => {
                self.record_model_failure(
                    job.prepared.ids().to_vec(),
                    Failure {
                        atom: Some(rejected.atom),
                        message: rejected.message,
                    },
                );
                return Task::none();
            }
        };
        let notes = force_field_caution(job, refined.field)
            .into_iter()
            .chain([refined.note]);
        let named = self.model_succeeded(job, refined.model, notes);
        if !self.error {
            self.xtb_model_spin(job.key, &refined.numbers);
        }
        named
    }
}
