//! Run Studio calculations and geometry cleanup, and route results to the originating tab.
#[cfg(not(target_arch = "wasm32"))]
use super::ComputeConfig;
use super::{
    Action, App, CleanOutcome, ComputeResult, ComputeTask, InspectorPage, InternalConstraint,
    Message, Studio, compute,
};
use iced::Task;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug)]
pub struct MdProgress {
    pub(super) step: usize,
    pub(super) steps: usize,
    pub(super) seconds: f64,
    pub(super) temperature_k: f64,
    pub(super) time_fs: f64,
    pub(super) coords: Arc<[[f64; 3]]>,
}

#[derive(Clone, Default)]
pub(super) struct Cancellation {
    pub(super) flag: Arc<AtomicBool>,
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) xtb: reshiki_xtb_worker::client::Cancel,
}

// The presence of a cancellation handle is the running state. A late
// completion must never clear the handle for a newer job on the same tab.
#[derive(Default)]
pub(super) struct Job {
    pub(super) id: u64,
    active: Option<Cancellation>,
}

impl Job {
    pub(super) fn running(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn start(&mut self) -> Cancellation {
        self.cancel();
        self.id = self.id.wrapping_add(1);
        self.active.insert(Cancellation::default()).clone()
    }

    pub(super) fn finish(&mut self, id: u64) -> bool {
        self.id == id && self.active.take().is_some()
    }

    pub(super) fn cancel(&mut self) -> bool {
        let Some(handle) = self.active.take() else {
            return false;
        };
        handle.flag.store(true, Ordering::Relaxed);
        #[cfg(not(target_arch = "wasm32"))]
        handle.xtb.cancel();
        true
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) async fn background<T: Send + 'static>(
    name: &'static str,
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work());
    });
    rx.await.map_err(|_| format!("{name} thread terminated"))?
}

impl App {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn studio3d_job_settings(&self, mut config: ComputeConfig) -> ComputeConfig {
        config.low_memory = self.appearance.mlip.low_memory;
        config.threads = self.xtb.settings.threads();
        config
    }

    pub(super) fn run_studio3d_compute(
        &mut self,
        force_local: bool,
        #[cfg_attr(target_arch = "wasm32", allow(unused_variables))] scan_index: Option<usize>,
    ) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        if !force_local
            && let Some(reason) = studio
                .compute
                .disabled_model(self.appearance.mlip.pet_disabled)
        {
            studio.status = reason.into();
            return Task::none();
        }
        if let Err(err) = studio.structure.validate_elements() {
            studio.status = err;
            return Task::none();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let scan = if let Some(index) = scan_index {
            let Some(scan) = studio
                .structure
                .constraints
                .get(index)
                .filter(|c| c.scan.is_some())
            else {
                studio.status = "Select an active scan constraint.".into();
                return Task::none();
            };
            if let Some(reason) = studio
                .compute
                .scan_unavailability(studio.structure.engine_input())
            {
                studio.status = reason.into();
                return Task::none();
            }
            Some(scan.clone())
        } else {
            None
        };
        #[cfg(not(target_arch = "wasm32"))]
        let is_scan = scan.is_some();
        #[cfg(target_arch = "wasm32")]
        let is_scan = false;
        if !is_scan {
            match studio.compute.task {
                ComputeTask::Neb => return self.run_studio_neb(false, force_local),
                ComputeTask::Conformers => return self.run_studio3d_conformers(force_local),
                _ => {}
            }
        }
        if !is_scan
            && let Some(reason) = studio
                .compute
                .unavailability_for_structure(&studio.structure, force_local)
        {
            studio.status = studio.compute.launch_error(reason);
            return Task::none();
        }
        let source_geom_id = studio.geometry_state_id;

        let is_periodic = studio.structure.cell.is_some();
        let use_native =
            !is_scan && !force_local && studio.compute.native_engine_ready(is_periodic);
        #[cfg(not(target_arch = "wasm32"))]
        let constrained_opt = use_native
            && studio.compute.task == ComputeTask::GeometryOpt
            && compute::has_frozen_internal(&studio.structure);
        let use_worker =
            !is_scan && !force_local && !use_native && studio.compute.worker_is_available();
        if !is_scan
            && !force_local
            && !use_native
            && !use_worker
            && (studio.compute.family != super::BackendFamily::Mlip
                || studio.compute.mlip_model != super::MlipModel::LocalDemo)
        {
            studio.status = "Engine unavailable. Choose another model.".into();
            return Task::none();
        }
        studio.active_slider = None;
        let tab_id = self.tab.id;
        studio.cancel_compute_if_running("Replaced by newer run");
        let cancel = studio.compute_job.start();
        let job_id = studio.compute_job.id;
        studio.compute_running_task = Some(studio.compute.task);
        studio.compute_is_scan = is_scan;
        studio.compute_is_worker = use_worker;
        studio.running_engine = if is_scan {
            "relaxed scan".into()
        } else if use_native || use_worker {
            studio.compute.target_engine_label(&studio.structure)
        } else {
            "Local Preview".into()
        };
        studio.mode_animating = false;
        studio.mode_last_tick = None;
        if is_scan {
            studio.page = InspectorPage::Compute;
            studio.status = "Running relaxed scan…".into();
        } else if use_native {
            studio.status = format!(
                "Running native {}…",
                studio.compute.target_engine_label(&studio.structure)
            );
        } else if use_worker {
            studio.compute.worker_status = "Running MLIP worker…".into();
            studio.status = format!(
                "Running {} in background…",
                studio.compute.target_engine_label(&studio.structure)
            );
        } else {
            studio.status = format!("Running local preview ({})…", studio.compute.task.label());
        }
        let structure = studio.structure.clone();
        let config = studio.compute.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let config = self.studio3d_job_settings(config);

        #[cfg(not(target_arch = "wasm32"))]
        let stream_md = use_native && config.task == ComputeTask::MolecularDynamics;
        #[cfg(not(target_arch = "wasm32"))]
        let (mut progress_tx, progress_rx) = iced::futures::channel::mpsc::channel(1);
        #[cfg(not(target_arch = "wasm32"))]
        let future = background("Compute", move || {
            if let Some(scan) = scan {
                compute::run_relaxed_scan_cancellable(
                    &structure,
                    &scan,
                    &config,
                    &cancel.xtb,
                    &cancel.flag,
                )
            } else if constrained_opt {
                compute::run_constrained_opt_cancellable(
                    &structure,
                    &config,
                    &cancel.xtb,
                    &cancel.flag,
                )
            } else if use_native {
                compute::run_native_xtb_or_mlip(&structure, &config, &cancel.xtb, |progress| {
                    // Never stall the integrator behind a slow or hidden viewport.
                    let _ = progress_tx.try_send(progress);
                })
            } else if use_worker {
                compute::try_run_stdio_worker_cancellable(&structure, &config, &cancel.flag)
            } else {
                compute::run_local_calculation_cancellable(&structure, &config, Some(&cancel.flag))
            }
        });

        #[cfg(target_arch = "wasm32")]
        let future = async move {
            compute::run_local_calculation_async(
                &structure,
                &config,
                Some(&cancel.flag),
                crate::web::yield_now,
            )
            .await
        };

        let completion = Task::perform(future, move |res| {
            Message::Tab(
                tab_id,
                Box::new(Message::Studio3d(Action::ComputeFinished(
                    tab_id,
                    job_id,
                    source_geom_id,
                    use_worker,
                    res,
                ))),
            )
        });
        #[cfg(not(target_arch = "wasm32"))]
        if stream_md {
            return Task::batch([
                completion,
                Task::run(progress_rx, move |progress| {
                    Message::Tab(
                        tab_id,
                        Box::new(Message::Studio3d(Action::MdProgress(
                            tab_id,
                            job_id,
                            source_geom_id,
                            progress,
                        ))),
                    )
                }),
            ]);
        }
        completion
    }

    pub(super) fn run_studio_neb(&mut self, preview: bool, force_local: bool) -> Task<Message> {
        let tab_id = self.tab.id;
        let Some(studio) = self.tab.studio3d.as_ref() else {
            return Task::none();
        };
        let n_images = match studio.neb_setup() {
            Ok(n) => n,
            Err(reason) => {
                if let Some(studio) = &mut self.tab.studio3d {
                    studio.status = reason;
                }
                return Task::none();
            }
        };
        let (Some(reactant), Some(product)) =
            (studio.neb_reactant.clone(), studio.neb_product.clone())
        else {
            return Task::none();
        };
        #[cfg(not(target_arch = "wasm32"))]
        let config = self.studio3d_job_settings(studio.compute.clone());
        let Some(studio) = self.tab.studio3d.as_mut() else {
            return Task::none();
        };
        if !preview
            && let Some(reason) = studio
                .compute
                .unavailability_for_structure(&reactant, force_local)
        {
            studio.status = reason.into();
            return Task::none();
        }
        let source_geom_id = studio.geometry_state_id;
        studio.cancel_compute_if_running("Replaced by newer run");
        let cancel = studio.compute_job.start();
        let job_id = studio.compute_job.id;
        studio.compute_running_task = Some(ComputeTask::Neb);
        studio.running_engine = if preview { "IDPP" } else { "CI-NEB" }.into();
        studio.compute_is_scan = false;
        studio.compute_is_worker = false;
        studio.reset_mode_animation();
        studio.status = if preview {
            format!("Interpolating {n_images} images with IDPP…")
        } else {
            format!("Running {n_images}-image CI-NEB…")
        };
        let calculate = move || {
            let (res, summary) = if preview {
                super::ensemble::build_idpp_preview(
                    &reactant,
                    &product,
                    n_images,
                    Some(&cancel.flag),
                )?
            } else {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let neb_cfg = super::ensemble::NebConfig {
                        num_images: n_images,
                        ..Default::default()
                    };
                    compute::run_neb_cancellable(
                        &reactant,
                        &product,
                        &config,
                        neb_cfg,
                        force_local,
                        &cancel.xtb,
                        &cancel.flag,
                    )?
                }
                #[cfg(target_arch = "wasm32")]
                return Err("CI-NEB runs in the desktop app.".into());
            };
            Ok((res, None, Some(summary)))
        };
        #[cfg(not(target_arch = "wasm32"))]
        let future = background("NEB", calculate);
        #[cfg(target_arch = "wasm32")]
        let future = async move { calculate() };
        Task::perform(future, move |res| {
            Message::Tab(
                tab_id,
                Box::new(Message::Studio3d(Action::EnsembleFinished(
                    tab_id,
                    job_id,
                    source_geom_id,
                    res,
                ))),
            )
        })
    }

    fn run_studio3d_conformers(&mut self, force_local: bool) -> Task<Message> {
        let tab_id = self.tab.id;
        #[cfg(not(target_arch = "wasm32"))]
        let (low_memory, threads) = (self.appearance.mlip.low_memory, self.xtb.settings.threads());
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        if let Some(reason) = studio
            .compute
            .unavailability_for_structure(&studio.structure, force_local)
        {
            studio.status = reason.into();
            return Task::none();
        }
        let source_geom_id = studio.geometry_state_id;
        let structure = studio.structure.clone();
        #[allow(unused_mut)]
        let mut config = studio.compute.clone();
        #[cfg(not(target_arch = "wasm32"))]
        {
            config.low_memory = low_memory;
            config.threads = threads;
        }

        // Conformer search
        let num_starts = studio
            .conformer_starts_input
            .trim()
            .parse::<usize>()
            .unwrap_or(12)
            .clamp(2, 48);
        let window_kcal = studio
            .conformer_window_input
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(10.0);
        let temp_k = studio
            .compute
            .temp_k_input
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 1.0)
            .unwrap_or(298.15);
        let conf_cfg = super::ensemble::ConformerConfig {
            num_starts,
            window_kcal,
            temperature_k: temp_k,
            ..super::ensemble::ConformerConfig::default()
        };
        studio.cancel_compute_if_running("Replaced by newer run");
        let cancel = studio.compute_job.start();
        let job_id = studio.compute_job.id;
        studio.compute_running_task = Some(studio.compute.task);
        studio.compute_is_scan = false;
        studio.compute_is_worker = false;
        studio.mode_animating = false;
        studio.running_engine = "conformer search".into();
        studio.status = format!("Running conformer search ({num_starts} starts)…");

        #[cfg(not(target_arch = "wasm32"))]
        let future = background("Conformers", move || {
            let (res, ensemble) = compute::run_conformer_search_cancellable(
                &structure,
                &config,
                conf_cfg,
                force_local,
                &cancel.xtb,
                &cancel.flag,
            )?;
            Ok((res, Some(ensemble), None))
        });

        #[cfg(target_arch = "wasm32")]
        let future = async move {
            let _ = (structure, config, conf_cfg, force_local, cancel);
            Err::<
                (
                    ComputeResult,
                    Option<super::ensemble::ConformerEnsemble>,
                    Option<super::ensemble::NebPathSummary>,
                ),
                String,
            >("Conformer search runs in the desktop app.".into())
        };

        Task::perform(future, move |res| {
            Message::Tab(
                tab_id,
                Box::new(Message::Studio3d(Action::EnsembleFinished(
                    tab_id,
                    job_id,
                    source_geom_id,
                    res,
                ))),
            )
        })
    }

    pub(super) fn run_studio3d_clean(
        &mut self,
        constraint: Option<InternalConstraint>,
        is_post_edit_relax: bool,
    ) -> Task<Message> {
        let Some(studio) = &mut self.tab.studio3d else {
            return Task::none();
        };
        if constraint.is_none()
            && let Some(reason) = studio
                .compute
                .disabled_model(self.appearance.mlip.pet_disabled)
        {
            studio.status = reason.into();
            return Task::none();
        }
        if studio.structure.atoms.is_empty() {
            studio.status = "Nothing to clean".into();
            return Task::none();
        }
        if let Err(err) = studio.structure.validate_elements() {
            studio.status = err;
            return Task::none();
        }
        if let Some(reason) = studio.clean_unavailable(constraint.is_some()) {
            studio.status = reason.into();
            return Task::none();
        }
        let source_geom_id = studio.geometry_state_id;
        let tab_id = self.tab.id;
        let cancel = studio.clean_job.start();
        let job_id = studio.clean_job.id;
        studio.status = if cfg!(target_arch = "wasm32") {
            "Cleaning geometry (Local Preview)…".into()
        } else if let Some(c) = constraint {
            format!("Relaxing around edited {}…", c.label())
        } else if studio.structure.cell.is_some() {
            "Cleaning periodic structure…".into()
        } else {
            "Cleaning geometry…".into()
        };

        let structure = studio.structure.clone();
        let config = studio.compute.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let config = self.studio3d_job_settings(config);

        #[cfg(not(target_arch = "wasm32"))]
        let future = background("Clean", move || {
            if let Some(c) = constraint {
                compute::run_relax_after_edit(&structure, c, &config, &cancel.xtb, &cancel.flag)
            } else {
                compute::run_clean_cascade(&structure, &config, 40, 3.5, &cancel.xtb, &cancel.flag)
            }
        });

        #[cfg(target_arch = "wasm32")]
        let future = async move {
            compute::run_browser_clean(&structure, &config, &cancel.flag, crate::web::yield_now)
                .await
        };

        Task::perform(future, move |res| {
            Message::Tab(
                tab_id,
                Box::new(Message::Studio3d(Action::CleanFinished(
                    tab_id,
                    job_id,
                    source_geom_id,
                    is_post_edit_relax,
                    res,
                ))),
            )
        })
    }
}

impl Studio {
    pub(super) fn clean_unavailable(&self, relax: bool) -> Option<&'static str> {
        (cfg!(target_arch = "wasm32") && (relax || compute::has_frozen_internal(&self.structure)))
            .then_some("Use the desktop app to relax with fixed internal coordinates.")
    }

    pub(super) fn apply_clean_result(
        &mut self,
        result: Result<CleanOutcome, String>,
        is_post_edit_relax: bool,
    ) -> bool {
        let outcome = match result {
            Ok(outcome) if outcome.coords.len() == self.structure.atoms.len() => outcome,
            Err(err) if err != "Canceled" => {
                self.status = err;
                return false;
            }
            _ => return false,
        };
        if !is_post_edit_relax {
            self.push_undo();
        }
        let mut coords = outcome.coords;
        for (atom, xyz) in self.structure.atoms.iter().zip(&mut coords) {
            if atom.frozen {
                *xyz = atom.xyz;
            }
        }
        self.structure.apply_frame(&coords, None);
        if let Some(before) = self.undo_stack.last() {
            self.structure.retire_changed_symmetry(&before.structure);
        }
        if is_post_edit_relax {
            self.allocate_state_id(true);
            self.invalidate_compute();
        }
        self.sync_selection_inputs();
        let verb = if is_post_edit_relax || outcome.internal_constraint_count > 0 {
            "Relaxed"
        } else {
            "Cleaned"
        };
        let mut details = format!(
            "{verb} · {} (ΔE {:+.2} eV)",
            outcome.engine_label, outcome.delta_e_ev
        );
        if outcome.internal_constraint_count > 0 {
            details.push_str(&format!(
                " · {} internal coordinates held by Wilson-B / SHAKE",
                outcome.internal_constraint_count
            ));
        }
        if outcome.held_frozen > 0 {
            details.push_str(&format!(" · {} frozen", outcome.held_frozen));
        }
        if let Some(note) = outcome.fallback_note {
            details.push_str(&format!(" [{note}]"));
        }
        self.status = details;
        true
    }

    pub(super) fn finish_compute(
        &mut self,
        source_geom_id: u64,
        is_worker: bool,
        result: Result<ComputeResult, String>,
    ) {
        self.compute_is_scan = false;
        self.compute_is_worker = false;
        if self.geometry_state_id != source_geom_id {
            self.compute_source_state_id = None;
            if is_worker {
                self.compute.worker_status = "Discarded stale worker result".into();
            }
            return;
        }
        match result {
            Ok(res) => {
                self.conformer_ensemble = None;
                self.neb_summary = None;
                if is_worker {
                    self.compute.worker_status = "Completed via JSONL worker".into();
                }
                self.status = res.completion_status();
                self.reset_mode_animation();
                self.compute_source_state_id = Some(source_geom_id);
                self.pre_apply_structure = None;
                self.compute_result = Some(res);
                self.result_history.take();
                self.show_working = false;
                self.bump_compute_rev();
                self.sync_selection_inputs();
            }
            Err(err) => {
                if is_worker {
                    self.compute.worker_status = format!("Worker error: {err}");
                    self.status = format!("Worker failed: {err}");
                } else {
                    self.status = err;
                }
            }
        }
    }
}

impl ComputeResult {
    fn completion_status(&self) -> String {
        let step = self.active_frame;
        if self.task == ComputeTask::Frequencies {
            let note = if self.non_stationary_frequencies() {
                " · Thermochemistry withheld"
            } else {
                ""
            };
            return format!(
                "Frequency analysis complete · {} modes{note}",
                self.modes.len()
            );
        }
        if self.task == ComputeTask::MolecularDynamics {
            let count = super::plural(self.frames.len(), "frame", "frames");
            return match self.final_frame().and_then(|f| f.time_fs) {
                Some(t) => format!("MD complete · {count} ({t:.1} fs)"),
                None => format!("MD complete · {count}"),
            };
        }
        let single_point = self.task == ComputeTask::SinglePoint;
        if !single_point && self.frames.first().is_some_and(|f| f.scan_value.is_some()) {
            let note = if self.converged {
                ""
            } else {
                " (some did not converge)"
            };
            return format!("Relaxed scan complete · {} points{note}", self.frames.len());
        }

        let summary = if single_point {
            "Single point complete".into()
        } else if self.converged {
            format!("Converged in {step} steps")
        } else {
            format!("Stopped at step {step}")
        };
        let Some(force) = self.current_frame().and_then(|f| self.frame_criterion(f)) else {
            return summary;
        };
        if !single_point
            && self.converged
            && let Some(stress) = self.final_frame().and_then(|f| f.stress_max_gpa)
        {
            return format!("{summary} (Fmax {force:.3} · σmax {stress:.2} GPa)");
        }
        let label = if self.uses_projected_force() {
            "max |Fα|"
        } else {
            "Fmax"
        };
        format!("{summary} ({label} {force:.3} eV/Å)")
    }
}
