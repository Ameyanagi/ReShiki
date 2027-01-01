//! Drive a starting-geometry refinement and keep its progress attached to the model job.
use super::{Failure, Job, Key, radical_subject};
use crate::app::{App, Message, xtb};
use iced::{Task, time::Instant};
use reshiki::{
    calculation_model::{
        CalculationModel, model_note,
        refine::{Refinement, nudge, refine_method, unpaired_electrons},
    },
    geometry::{ForceField, ModelGeneration, Prepared},
    models3d::{Display, Model3d},
    qcdata::{Frame, XtbMethod},
    science,
};
use reshiki_xtb_worker::{client::Cancel, protocol::MlipOpen};

pub(super) struct Refining {
    refinement: Refinement,
    method_label: String,
    /// Step index and its energy in Hartree, when the optimizer reports one.
    last_step: Option<(usize, f64)>,
    started: Instant,
    status: String,
    _worker: Worker,
}

/// An in-flight refinement of a directly seeded coordination / haptic model
/// (`Kind::MultiCenter`) that bypasses the force-field worker.
pub(crate) struct SeededJob {
    pub(super) key: Key,
    pub(super) current: Key,
    pub(super) atoms: Vec<u64>,
    display: Display,
    reaction: Option<u64>,
    target: Option<usize>,
    seed: i32,
    method_label: String,
    model: Model3d,
    frame: Frame,
    last_step: Option<(usize, f64)>,
    pub(super) started: Instant,
    status: String,
    _worker: Worker,
}

impl SeededJob {
    fn seconds(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    pub(super) fn line(&self) -> String {
        let method = &self.method_label;
        let step = self.last_step.map_or(0, |(step, _)| step);
        let seconds = self.seconds();
        format!("Refining the 3D start with {method} · step {step} · {seconds:.1} s")
    }

    pub(super) fn display_for(&self, doc: &reshiki::document::Document) -> Display {
        self.target
            .and_then(|i| doc.models.get(i))
            .map_or(self.display, |model| model.display)
    }
}

/// Select the refinement method for a 3D model, respecting Settings -> Calculations ->
/// "3D model method" while automatically falling back when elements or spin/charge
/// require a different backend (e.g. g-xTB for lanthanides/actinides > Rn).
pub(super) fn choose_refiner(app: &App, frame: &Frame) -> (XtbMethod, Option<MlipOpen>, String) {
    use crate::appearance::Model3dMethod;

    let elements_ok = frame
        .numbers
        .iter()
        .all(|&z| (1..=86).contains(&z) && !(57..=71).contains(&z));
    let active_mlip = || {
        if !elements_ok {
            return None;
        }
        let model = app.appearance.mlip.active_model(None)?;
        let id = model.id.to_ascii_lowercase();
        let conservative = !id.contains("direct");
        let neutral_closed_shell = frame.charge == 0 && frame.multiplicity == 1;
        if conservative && (neutral_closed_shell || model.charge_spin_aware) {
            let open = app.appearance.mlip.to_worker_open(
                None,
                reshiki::calculation_result::MlipElectronicOverride::Disabled,
            )?;
            Some((XtbMethod::Mlip, Some(open), model.name.clone()))
        } else {
            None
        }
    };
    match app.appearance.model_3d_method {
        Model3dMethod::Auto | Model3dMethod::Mlip => {
            if let Some(mlip) = active_mlip() {
                return mlip;
            }
            let method = refine_method(&frame.numbers);
            (method, None, method.label().to_owned())
        }
        Model3dMethod::GfnFf => {
            let method = if elements_ok {
                XtbMethod::GfnFf
            } else {
                refine_method(&frame.numbers)
            };
            (method, None, method.label().to_owned())
        }
        Model3dMethod::Gfn2Xtb | Model3dMethod::Uff => {
            let method = refine_method(&frame.numbers);
            (method, None, method.label().to_owned())
        }
        Model3dMethod::GXtb => (XtbMethod::GXtb, None, XtbMethod::GXtb.label().to_owned()),
    }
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
    #[cfg(test)]
    pub(super) fn frame(&self) -> &Frame {
        self.refinement.frame()
    }

    fn seconds(&self) -> f64 {
        self.started.elapsed().as_secs_f64()
    }

    fn line(&self, prepared: &Prepared) -> String {
        let method = &self.method_label;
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
        Some(refining.line(&job.build.prepared))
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
        mut refinement: Refinement,
    ) -> Task<Message> {
        let (method, mlip_open, method_label) = choose_refiner(self, refinement.frame());
        refinement.set_method(method);
        let mut job = refinement.job(self.xtb.settings.threads());
        if method == XtbMethod::Mlip
            && let Some(open) = mlip_open
        {
            job.method = reshiki_xtb_worker::protocol::Method::Mlip;
            job.mlip = Some(open);
        }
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
            method_label,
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

    pub(super) fn start_seeded_model_refinement(
        &mut self,
        atoms: Vec<u64>,
        model: Model3d,
        display: Display,
        generation: ModelGeneration,
        reaction: Option<u64>,
    ) -> Task<Message> {
        let Some(mut frame) = seeded_frame(&self.tab.doc, &model) else {
            return self.apply_seeded_model(model, display, generation, reaction, vec![]);
        };
        // Apply small deterministic nudges so symmetric seeds can relax cleanly.
        for (index, xyz) in frame.positions_angstrom.iter_mut().enumerate() {
            for (axis, coordinate) in xyz.iter_mut().enumerate() {
                *coordinate += nudge(index, axis);
            }
        }
        let (method, mlip_open, method_label) = choose_refiner(self, &frame);
        let config = xtb::state::Config {
            task: xtb::state::Task::Optimize,
            method,
            charge: frame.charge,
            unpaired: frame.multiplicity - 1,
            solvent: None,
            xtb68: false,
            accuracy: None,
            temperature_k: None,
            max_iterations: None,
            threads: self.xtb.settings.threads(),
            tight: false,
            fixed: vec![],
            mlip_model: mlip_open.as_ref().map(|m| m.model_id.clone()),
            mlip_electronic: reshiki::calculation_result::MlipElectronicOverride::Disabled,
        };
        let mut job = xtb::job(&config, &frame, vec![]);
        job.mlip = mlip_open;

        if let Some(old) = self.tab.model_job.take() {
            let _ = self.xtb_model_finished(old.key, Some("Another 3D model was started"));
        }
        if let Some(old) = self.tab.seeded_model_job.take() {
            let _ = self.xtb_model_finished(old.key, Some("Another 3D model was started"));
        }
        self.tab.model_serial = self.tab.model_serial.wrapping_add(1);
        let key = self.model_key();
        let cancel = Cancel::default();
        let worker_cancel = cancel.clone();
        use iced::futures::{StreamExt, stream};
        let events = stream::once(async move { xtb::run::start(job, worker_cancel) }).flatten();
        let (task, handle) = Task::run(events, move |event| {
            Message::Models3d(super::Action::SeededRefined(key, event))
        })
        .abortable();
        let mut seeded = SeededJob {
            key,
            current: key,
            atoms,
            display,
            reaction,
            target: generation.target,
            seed: generation.seed,
            method_label,
            model,
            frame,
            last_step: None,
            started: Instant::now(),
            status: String::new(),
            _worker: Worker {
                cancel,
                _handle: handle.abort_on_drop(),
            },
        };
        let line = seeded.line();
        seeded.status = format!("{line} · Esc cancels");
        self.status.clone_from(&seeded.status);
        self.error = false;
        self.xtb_model_stage(key, line);
        self.tab.seeded_model_job = Some(seeded);
        task
    }

    pub(super) fn seeded_model_refined(&mut self, key: Key, event: xtb::RunEvent) -> Task<Message> {
        let current = self.model_key();
        if self
            .tab
            .seeded_model_job
            .take_if(|job| job.key == key && job.current != current)
            .is_some()
        {
            return self.xtb_model_finished(key, Some("Drawing changed"));
        }
        let Some(job) = self
            .tab
            .seeded_model_job
            .as_mut()
            .filter(|job| job.key == key)
        else {
            return Task::none();
        };
        match event {
            xtb::RunEvent::Done(result) => {
                let Some(mut job) = self.tab.seeded_model_job.take() else {
                    return Task::none();
                };
                if job.current != self.model_key() || self.tab.drawing_edit_active() {
                    self.status = "Drawing changed · 3D model not applied".into();
                    self.error = false;
                    return self.xtb_model_finished(key, Some("Drawing changed"));
                }
                let applied = self.finish_seeded_model_refinement(&mut job, result);
                return Task::batch([applied, self.xtb_model_finished(key, None)]);
            }
            xtb::RunEvent::Steps {
                first, energies, ..
            } => {
                if let Some(&energy) = energies.last() {
                    job.last_step = Some((first + energies.len() - 1, energy));
                }
            }
            xtb::RunEvent::Hessian => return Task::none(),
            xtb::RunEvent::Tick => {}
        }
        let line = job.line();
        if self.status == job.status {
            job.status = format!("{line} · Esc cancels");
            self.status.clone_from(&job.status);
            self.error = false;
        }
        self.xtb_model_stage(key, line);
        Task::none()
    }

    fn finish_seeded_model_refinement(
        &mut self,
        job: &mut SeededJob,
        result: Result<std::sync::Arc<xtb::run::Report>, reshiki_xtb_jobs::Failure>,
    ) -> Task<Message> {
        let validated = result
            .map_err(|error| format!("failed: {}", error.to_string().trim_end_matches('.')))
            .and_then(|report| {
                if report.positions.len() != job.frame.numbers.len() {
                    return Err("returned a different number of atoms".into());
                }
                if report.positions.iter().flatten().any(|v| !v.is_finite()) {
                    return Err("returned non-finite coordinates".into());
                }
                job.frame.positions_angstrom.clone_from(&report.positions);
                match science::stereo_changes(&self.tab.doc, &job.frame.drawing_atoms, &job.frame) {
                    Ok(changes) if !changes.is_empty() => {
                        return Err("changed the stereochemistry".into());
                    }
                    Err(_) => {
                        return Err("could not check the stereochemistry".into());
                    }
                    Ok(_) => {}
                }
                Ok(report)
            });
        let note = match validated {
            Ok(report) => {
                if !job.model.set_frame_positions(&report.positions) {
                    format!(
                        "{} refinement returned mismatched atom ordering; showing approximate starting geometry",
                        job.method_label
                    )
                } else {
                    let steps = report.steps;
                    let seconds = job.seconds();
                    let method = &job.method_label;
                    if report.converged {
                        let step = if steps == 1 { "step" } else { "steps" };
                        format!("Refined with {method} · {steps} {step}, {seconds:.1} s")
                    } else {
                        format!(
                            "Refined with {method} · stopped after {steps} steps, not converged"
                        )
                    }
                }
            }
            Err(reason) => format!(
                "{} refinement {reason}; showing approximate starting geometry",
                job.method_label
            ),
        };
        let generation = ModelGeneration {
            target: job.target,
            force_field: ForceField::Uff,
            seed: job.seed,
        };
        let model = job.model.clone();
        let display = job.display;
        let reaction = job.reaction;
        let key = job.key;
        let frame = job.frame.clone();
        let task = self.apply_seeded_model_with_key(
            Some(key),
            model,
            display,
            generation,
            reaction,
            vec![note],
        );
        if !self.error {
            self.xtb_model_spin(key, &frame.numbers);
        }
        task
    }

    pub(super) fn apply_seeded_model(
        &mut self,
        model: Model3d,
        display: Display,
        generation: ModelGeneration,
        reaction: Option<u64>,
        extra_notes: Vec<String>,
    ) -> Task<Message> {
        self.apply_seeded_model_with_key(None, model, display, generation, reaction, extra_notes)
    }

    fn apply_seeded_model_with_key(
        &mut self,
        key: Option<Key>,
        mut model: Model3d,
        display: Display,
        generation: ModelGeneration,
        reaction: Option<u64>,
        extra_notes: Vec<String>,
    ) -> Task<Message> {
        model.seed = generation.seed;
        if !extra_notes.is_empty() {
            model.notes = extra_notes
                .into_iter()
                .map(|note| model_note(&note))
                .take(16)
                .collect();
        }
        let notes = model.notes.clone();
        if reaction.is_some() {
            if let Some(key) = key {
                let staged = CalculationModel::new(&self.tab.doc, model, generation.target);
                self.xtb_stage_model(key, staged);
            }
        } else if let Some(index) = generation.target {
            self.replace_model(index, model);
        } else {
            self.add_model(model, display);
        }
        if !self.error {
            for note in &notes {
                self.status.push_str(" · ");
                self.status.push_str(note);
            }
        }
        Task::none()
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
        let line = refining.line(&job.build.prepared);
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
            &job.build.prepared,
            job.rough.as_ref(),
            result.as_deref(),
            refining.started,
        ) {
            Ok(refined) => refined,
            Err(rejected) => {
                self.record_model_failure(
                    job.build.prepared.ids().to_vec(),
                    Failure {
                        atom: Some(rejected.atom),
                        message: rejected.message,
                    },
                );
                return Task::none();
            }
        };
        let named = self.model_succeeded(job, refined.model, refined.field, Some(refined.note));
        if !self.error {
            self.xtb_model_spin(job.key, &refined.numbers);
        }
        named
    }
}

pub(super) fn seeded_frame(doc: &reshiki::document::Document, model: &Model3d) -> Option<Frame> {
    let mut temp = doc.clone();
    // Replace all existing models in the temporary document so `science::launch`
    // always extracts the newly seeded model rather than an older or stale model
    // for the same drawing atoms (e.g. during Update or Regenerate).
    temp.models = vec![model.clone()];
    let first = model.geometry_sources().into_iter().flatten().next()?;
    let (charge, multiplicity) = science::drawn_state(&temp, first);
    let launch = science::launch(&temp, first, charge, multiplicity).ok()?;
    let expected_atoms = model.atoms.len() + model.hydrogens.len();
    if launch.frame.numbers.len() != expected_atoms {
        return None;
    }
    let mut frame = (*launch.frame).clone();
    let unpaired = unpaired_electrons(&frame.numbers, charge, multiplicity - 1);
    frame.multiplicity = unpaired + 1;
    frame.drawing_atoms = launch.atoms;
    Some(frame)
}
