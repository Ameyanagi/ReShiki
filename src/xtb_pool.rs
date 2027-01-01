//! A sendable potential backed by a thread-affine xTB session.

use reshiki_optimize::{Accuracy, EvalError, Potential};
use reshiki_xtb_worker::{
    client::{Cancel, Error, Limits, Session},
    protocol::{
        Compute, Computed, Engine, ErrorKind, HessianRequest, Method, Open, ThermoRequest, Units,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
};

pub struct Worker {
    requests: Option<Sender<Compute>>,
    results: Receiver<Result<Computed, Error>>,
    thread: Option<JoinHandle<()>>,
    pub gradients: usize,
    pub(crate) mlip: Option<crate::qcdata::MlipSettings>,
    pub evaluations: Vec<Evaluation>,
    scf: ScfTrace,
    last_gradient: Option<GradientScf>,
    endpoint_gradients: Vec<GradientScf>,
}

pub struct HessianAnalysis {
    pub frequencies_cm1: Vec<f64>,
    pub hessian: Vec<f64>,
}

/// One completed worker request, retained without its large property arrays.
pub struct Evaluation {
    pub energy: f64,
    pub scf_iterations: usize,
    pub seconds: f64,
    pub retry_rung: Option<usize>,
    pub electronic_temperature_k: Option<f64>,
}

struct GradientScf {
    positions: Vec<f64>,
    energy: f64,
    temperature_k: Option<f64>,
}

#[derive(Clone, Default)]
pub struct ScfTrace(Arc<Mutex<ScfTraceState>>);

#[derive(Default)]
struct ScfTraceState {
    stage: &'static str,
    summary: ScfSummary,
    announced_temperature: f64,
    announce: Option<Box<dyn Fn(f64) + Send + Sync>>,
}

#[derive(Clone, Default)]
pub struct ScfSummary {
    pub by_stage: BTreeMap<&'static str, usize>,
    heated_evaluations: usize,
    heated_stages: BTreeSet<&'static str>,
    max_temperature_k: f64,
}

impl ScfSummary {
    pub fn verification_stage(&self) -> Option<&'static str> {
        [
            "endpoints",
            "saddle",
            "frequencies",
            "irc",
            "thermochemistry",
        ]
        .into_iter()
        .find(|stage| self.by_stage.contains_key(stage))
    }

    pub fn verification_warning(&self) -> Option<String> {
        let stage = self.verification_stage()?;
        Some(format!(
            "Barrier unverified because {stage} used SCF retry settings"
        ))
    }

    pub fn temperature_warning(&self) -> Option<String> {
        let count = self.heated_evaluations;
        if count == 0 {
            return None;
        }
        let label = if count == 1 {
            "evaluation"
        } else {
            "evaluations"
        };
        let stages = if self.by_stage.len() == 1 && self.by_stage.contains_key("neb") {
            "NEB band only · barrier verification unaffected".into()
        } else {
            self.heated_stages
                .iter()
                .map(|&stage| match stage {
                    "endpoint_build" => "endpoint preparation",
                    "endpoints" => "endpoint evaluation",
                    "neb" => "NEB band",
                    "saddle" => "saddle refinement",
                    "frequencies" => "frequency analysis",
                    "irc" => "IRC",
                    _ => stage,
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        Some(format!(
            "{count} {label} needed a higher electronic temperature (up to {} K) · {stages}",
            self.max_temperature_k
        ))
    }
}

impl ScfTrace {
    fn state(&self) -> MutexGuard<'_, ScfTraceState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn with_progress(announce: impl Fn(f64) + Send + Sync + 'static) -> Self {
        let trace = Self::default();
        trace.state().announce = Some(Box::new(announce));
        trace
    }

    pub fn enter(&self, stage: &'static str) {
        let mut state = self.state();
        if state.stage != stage {
            state.stage = stage;
            state.announced_temperature = 0.;
        }
    }

    pub fn summary(&self) -> ScfSummary {
        self.state().summary.clone()
    }

    fn record(&self, evaluation: &Evaluation, base_temperature_k: f64, hottest: f64) -> bool {
        let mut state = self.state();
        let stage = state.stage;
        if evaluation.retry_rung.is_some_and(|rung| rung > 0) {
            *state.summary.by_stage.entry(stage).or_default() += 1;
            if hottest > base_temperature_k {
                state.summary.heated_evaluations += 1;
                state.summary.heated_stages.insert(stage);
                state.summary.max_temperature_k = state.summary.max_temperature_k.max(hottest);
            }
            if hottest > state.announced_temperature {
                state.announced_temperature = hottest;
                if let Some(announce) = &state.announce {
                    announce(hottest);
                }
            }
        }
        stage == "endpoints"
    }
}

impl Worker {
    #[cfg(test)]
    pub(crate) fn with_transport(
        requests: Sender<Compute>,
        results: Receiver<Result<Computed, Error>>,
    ) -> Self {
        Self {
            requests: Some(requests),
            results,
            thread: None,
            gradients: 0,
            mlip: None,
            evaluations: Vec::new(),
            scf: ScfTrace::default(),
            last_gradient: None,
            endpoint_gradients: Vec::new(),
        }
    }

    pub fn start(
        executable: PathBuf,
        open: Open,
        limits: Limits,
        cancel: Cancel,
    ) -> Result<(Self, Engine, u32), EvalError> {
        let (requests, incoming) = mpsc::channel();
        let (outgoing, results) = mpsc::channel();
        let (ready, started) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("ts-xtb".into())
            .spawn(move || {
                let startup = (|| {
                    let (mut session, hello) = Session::start(&executable, limits, &cancel)?;
                    let engine = hello.engine_for(open.method).ok_or(Error::Unavailable)?;
                    let opened = session.open(&open, &cancel)?;
                    Ok((session, engine, opened.uhf))
                })();
                match startup {
                    Ok((mut session, engine, uhf)) => {
                        if ready.send(Ok((engine, uhf))).is_ok() {
                            for request in incoming {
                                if outgoing.send(session.compute(&request, &cancel)).is_err() {
                                    break;
                                }
                            }
                        }
                        let _ = session.close(&cancel);
                    }
                    Err(error) => {
                        let _ = ready.send(Err(error));
                    }
                }
            })
            .map_err(|error| {
                EvalError::Failed(format!("cannot start xTB session thread: {error}"))
            })?;
        let (engine, uhf) = started.recv().map_err(disconnected)?.map_err(eval_error)?;
        Ok((
            Self {
                requests: Some(requests),
                results,
                thread: Some(thread),
                gradients: 0,
                mlip: None,
                evaluations: Vec::new(),
                scf: ScfTrace::default(),
                last_gradient: None,
                endpoint_gradients: Vec::new(),
            },
            engine,
            uhf,
        ))
    }

    pub fn trace_scf(&mut self, trace: &ScfTrace) {
        self.scf = trace.clone();
        self.endpoint_gradients.clear();
        self.last_gradient = None;
    }

    fn compute(&mut self, request: Compute) -> Result<Computed, EvalError> {
        let gradient_positions = request
            .positions
            .as_ref()
            .filter(|_| request.gradient)
            .cloned();
        self.requests
            .as_ref()
            .ok_or_else(|| disconnected("closed"))?
            .send(request)
            .map_err(disconnected)?;
        let computed = self
            .results
            .recv()
            .map_err(disconnected)?
            .map_err(eval_error)?;
        self.mlip.clone_from(&computed.settings.mlip);
        let scf = computed.scf.as_ref();
        let evaluation = Evaluation {
            energy: computed.energy,
            scf_iterations: scf.map_or(0, |scf| scf.iterations),
            seconds: computed.seconds,
            retry_rung: scf
                .and_then(|scf| scf.retry.as_ref())
                .map(|retry| retry.rung),
            electronic_temperature_k: scf.map(|scf| scf.electronic_temperature_k),
        };
        let hottest = computed
            .composite
            .as_ref()
            .map_or(0.0, |composite| {
                composite
                    .parts
                    .values()
                    .chain(
                        composite
                            .hessian_parts
                            .iter()
                            .flat_map(|parts| parts.values()),
                    )
                    .map(|part| part.electronic_temperature_k)
                    .fold(0.0, f64::max)
            })
            .max(evaluation.electronic_temperature_k.unwrap_or_default());
        let method_default = if computed.method == Method::Gfn2 {
            300.
        } else {
            0.
        };
        let base = computed
            .settings
            .scf
            .electronic_temperature_k
            .unwrap_or(method_default);
        let endpoint = self.scf.record(&evaluation, base, hottest);
        if let Some(positions) = gradient_positions {
            let sample = GradientScf {
                positions: positions.into_flattened(),
                energy: evaluation.energy,
                temperature_k: evaluation.electronic_temperature_k,
            };
            if endpoint {
                self.endpoint_gradients.push(sample);
            } else {
                self.last_gradient = Some(sample);
            }
        }
        self.evaluations.push(evaluation);
        Ok(computed)
    }

    fn analyze_hessian(
        &mut self,
        positions: &[f64],
        request: HessianRequest,
    ) -> Result<Computed, EvalError> {
        self.compute(Compute {
            positions: Some(positions.as_chunks::<3>().0.to_vec()),
            units: Units::Bohr,
            hessian: Some(request),
            ..Compute::default()
        })
    }

    pub fn checked_hessian(
        &mut self,
        positions: &[f64],
        masses_amu: &[f64],
    ) -> Result<Computed, EvalError> {
        let computed = self.analyze_hessian(
            positions,
            HessianRequest {
                masses_amu: Some(masses_amu.to_vec()),
                thermo: ThermoRequest {
                    symmetry_number: Some(1),
                    ..ThermoRequest::default()
                },
            },
        )?;
        if computed.vibrations.is_none() {
            return Err(EvalError::Failed(
                "the xTB worker returned no vibrational analysis".into(),
            ));
        }
        Ok(computed)
    }

    pub fn check_hessian(
        &mut self,
        positions: &[f64],
        masses_amu: &[f64],
    ) -> Result<HessianAnalysis, EvalError> {
        let computed = self.checked_hessian(positions, masses_amu)?;
        let vibrations = computed.vibrations.ok_or_else(|| {
            EvalError::Failed("the xTB worker returned no vibrational analysis".into())
        })?;
        Ok(HessianAnalysis {
            frequencies_cm1: vibrations.frequencies_cm1,
            hessian: computed.hessian,
        })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // Close the request channel before joining, so an idle session can
        // close and reap its process. Active requests share the caller's Cancel.
        self.requests.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Potential for Worker {
    fn electronic_temperature_k(&self, positions: &[f64], energy: f64) -> Option<f64> {
        self.last_gradient
            .iter()
            .chain(self.endpoint_gradients.iter().rev())
            .find(|sample| sample.energy == energy && sample.positions == positions)
            .and_then(|sample| sample.temperature_k)
    }

    fn evaluate(
        &mut self,
        positions: &[f64],
        gradient: &mut [f64],
        _accuracy: Accuracy,
    ) -> Result<f64, EvalError> {
        self.gradients += 1;
        let computed = self.compute(Compute {
            positions: Some(positions.as_chunks::<3>().0.to_vec()),
            units: Units::Bohr,
            gradient: true,
            ..Compute::default()
        })?;
        let rows = computed
            .gradient
            .filter(|rows| rows.as_flattened().len() == gradient.len())
            .ok_or_else(|| {
                EvalError::Failed("the xTB worker returned an invalid gradient".into())
            })?;
        gradient.copy_from_slice(rows.as_flattened());
        Ok(computed.energy)
    }

    fn hessian(&mut self, positions: &[f64], out: &mut [f64]) -> Option<Result<(), EvalError>> {
        Some(
            self.analyze_hessian(positions, HessianRequest::default())
                .and_then(|computed| {
                    if computed.hessian.len() != out.len() {
                        return Err(EvalError::Failed(
                            "the xTB worker returned an invalid Hessian".into(),
                        ));
                    }
                    out.copy_from_slice(&computed.hessian);
                    Ok(())
                }),
        )
    }
}

fn disconnected(_: impl std::fmt::Display) -> EvalError {
    EvalError::Failed("the xTB session thread disconnected".into())
}

fn eval_error(error: Error) -> EvalError {
    match error {
        Error::Cancelled => EvalError::Cancelled,
        Error::Engine {
            kind: ErrorKind::Scf,
            message,
        } => EvalError::Scf(message),
        Error::Unsupported(message) => EvalError::Failed(message),
        error => EvalError::Failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn worker_records_each_completed_retry_once_in_its_stage() {
        let (requests, incoming) = mpsc::channel();
        let (outgoing, results) = mpsc::channel();
        let mut worker = Worker::with_transport(requests, results);
        let (announce, announcements) = mpsc::channel();
        let trace = ScfTrace::with_progress(move |temperature| announce.send(temperature).unwrap());
        worker.trace_scf(&trace);

        let respond = |rung: usize, temperature: f64, energy: f64| {
            let mut computed: Computed = serde_json::from_value(json!({
                "method": "gfn2", "conventions": "axtb", "engine_conventions": "axtb", "numerics": "test",
                "settings": {"charge": 0, "uhf": 0, "scf": {"electronic_temperature_k": 300.}, "threads": 1},
                "energy": energy, "energy_terms": {}, "gradient": [[0., 0., 0.]],
                "homo_lumo_gap_ev": null, "near_degenerate": false,
                "scf": {"iterations": 3, "start": "eeq", "electronic_temperature_k": temperature,
                        "retry": {"rung": rung, "of": 2}},
                "arrays": [], "seconds": 0.1,
            })).unwrap();
            computed.hessian = vec![0.; 9];
            outgoing.send(Ok(computed)).unwrap();
        };
        let positions = [0., 0., 0.];
        trace.enter("endpoints");
        for (rung, temperature, energy) in [(1, 1000., -1.), (0, 300., -0.9)] {
            respond(rung, temperature, energy);
            worker
                .evaluate(&positions, &mut [0.; 3], Accuracy::Normal)
                .unwrap();
        }
        assert_eq!(
            worker.electronic_temperature_k(&positions, -1.),
            Some(1000.)
        );
        assert_eq!(
            worker.electronic_temperature_k(&positions, -0.9),
            Some(300.)
        );

        trace.enter("neb");
        respond(1, 1000., -0.8);
        worker
            .evaluate(&positions, &mut [0.; 3], Accuracy::Normal)
            .unwrap();
        trace.enter("frequencies");
        respond(2, 3000., -0.7);
        worker.hessian(&positions, &mut [0.; 9]).unwrap().unwrap();
        assert_eq!(incoming.try_iter().count(), 4);
        assert_eq!(worker.evaluations[3].retry_rung, Some(2));
        assert_eq!(worker.evaluations[3].electronic_temperature_k, Some(3000.));
        assert_eq!(
            trace.summary().by_stage,
            BTreeMap::from([("endpoints", 1), ("neb", 1), ("frequencies", 1)])
        );
        assert_eq!(
            announcements.try_iter().collect::<Vec<_>>(),
            [1000., 1000., 3000.]
        );
        assert_eq!(
            trace.summary().temperature_warning().as_deref(),
            Some(
                "3 evaluations needed a higher electronic temperature (up to 3000 K) · endpoint evaluation, frequency analysis, NEB band"
            )
        );

        let trace = ScfTrace::default();
        worker.trace_scf(&trace);
        for stage in [
            reshiki_optimize::ts::Stage::Neb,
            reshiki_optimize::ts::Stage::Irc,
        ] {
            trace.enter(stage.key());
            respond(1, 1000., -0.6);
            worker
                .evaluate(&positions, &mut [0.; 3], Accuracy::Normal)
                .unwrap();
            let summary = trace.summary();
            assert_eq!(summary.by_stage.get(stage.key()), Some(&1));
            if stage == reshiki_optimize::ts::Stage::Neb {
                assert!(summary.verification_stage().is_none());
                assert!(
                    summary
                        .temperature_warning()
                        .unwrap()
                        .contains("NEB band only · barrier verification unaffected")
                );
            } else {
                assert_eq!(summary.verification_stage(), Some("irc"));
                assert!(
                    summary
                        .temperature_warning()
                        .unwrap()
                        .ends_with("IRC, NEB band")
                );
            }
        }
    }
}
