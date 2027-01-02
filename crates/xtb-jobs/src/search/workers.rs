//! A worker session is thread-affine. Keep it on one thread across generations,
//! and let the coordinator consume the replies in proposal order.
use super::*;
use crate::periodic::Relaxed;
use std::sync::{Arc, Mutex, mpsc};

type Reply = Result<Relaxed, Failure>;
type Request = (Structure, mpsc::Sender<Reply>);

pub(super) struct Workers(mpsc::Sender<Request>);

impl Workers {
    pub fn submit(&self, start: Structure) -> Result<mpsc::Receiver<Reply>, Failure> {
        let (tx, rx) = mpsc::channel();
        self.0
            .send((start, tx))
            .map_err(|_| Failure::crashed("Crystal search worker stopped"))?;
        Ok(rx)
    }
}

pub(super) fn with_workers<T>(
    exe: &Path,
    model: &SearchModel,
    options: &Options,
    total: usize,
    cancel: &Cancel,
    search: impl FnOnce(&Workers) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let count = options
        .workers
        .min(options.population)
        .min(options.max_relaxations_per_size);
    let threads = (crate::threads(0) / count as u32).max(1);
    let opts = CellOptOptions {
        max_steps: options.steps,
        ..Default::default()
    };
    // The process CPU limit is cumulative across the entire search.
    let budget = options.steps.saturating_add(1).saturating_mul(total);
    let (tx, rx) = mpsc::channel::<Request>();
    let queue = Arc::new(Mutex::new(rx));
    // A sibling may be awaiting an earlier reply while a later worker
    // fails. Preserve that original diagnostic across channel shutdown.
    let failure = std::sync::OnceLock::<Failure>::new();
    let result = std::thread::scope(|scope| {
        let failed = &failure;
        #[cfg(feature = "pet-native")]
        let pet = match model {
            SearchModel::Pet(config) if count > 1 => Some(crate::periodic::PetBatch::start(
                scope, config, count, cancel, failed,
            )?),
            _ => None,
        };
        let mut handles = Vec::with_capacity(count);
        for _ in 0..count {
            let queue = Arc::clone(&queue);
            #[cfg(feature = "pet-native")]
            let pet = pet.clone();
            handles.push(
                std::thread::Builder::new()
                    .name("crystal-relax".into())
                    .spawn_scoped(scope, move || {
                        #[cfg(feature = "pet-native")]
                        let mut worker = pet.map(SearchWorker::batched_pet);
                        #[cfg(not(feature = "pet-native"))]
                        let mut worker = None;
                        loop {
                            // Never hold the queue lock during a relaxation.
                            let next = queue.lock().unwrap().recv();
                            let Ok((start, reply)) = next else { break };
                            let result = (|| {
                                if let Some(error) = failed.get() {
                                    return Err(error.clone());
                                }
                                if cancel.is_cancelled() {
                                    return Err(crate::run::canceled());
                                }
                                if worker.is_none() {
                                    worker = Some(SearchWorker::open(
                                        exe,
                                        &start,
                                        model.clone(),
                                        budget,
                                        threads,
                                        cancel,
                                    )?);
                                }
                                worker
                                    .as_mut()
                                    .unwrap()
                                    .relax(start, &opts, cancel, || failed.get().is_some())
                            })();
                            if let Err(error) = &result {
                                failed.get_or_init(|| error.clone());
                                let _ = reply.send(result);
                                break;
                            }
                            if reply.send(result).is_err() {
                                break;
                            }
                        }
                        if let Some(w) = worker {
                            w.close(cancel)?;
                        }
                        Ok::<_, Failure>(())
                    })
                    .map_err(|e| Failure::Other(e.to_string()))?,
            );
        }
        drop(queue);
        let result = search(&Workers(tx));
        if let Err(error) = &result {
            failed.get_or_init(|| error.clone());
        }
        for handle in handles {
            if let Err(error) = handle
                .join()
                .unwrap_or_else(|_| Err(Failure::crashed("Crystal relaxation thread panicked")))
            {
                failed.get_or_init(|| error);
            }
        }
        result
    });
    failure.into_inner().map_or(result, Err)
}

#[cfg(test)]
fn test_options(workers: usize) -> Options {
    Options {
        workers,
        population: 2,
        max_relaxations_per_size: 2,
        steps: 1,
        seed: 1,
        random_only: false,
        explore: false,
        budget: None,
        grow_to: None,
        restack: false,
        space_groups: false,
        live: false,
    }
}

#[test]
fn cancellation_reaches_reused_workers_before_opening_a_model() {
    let options = test_options(2);
    let cancel = Cancel::default();
    let model = SearchModel::MaceMetal(PathBuf::new());
    let result = with_workers(Path::new(""), &model, &options, 2, &cancel, |workers| {
        cancel.cancel();
        let start = Structure {
            numbers: vec![14],
            cell_ang: [[0., 2.7, 2.7], [2.7, 0., 2.7], [2.7, 2.7, 0.]],
            positions_ang: vec![[0.; 3]],
        };
        workers.submit(start)?.recv().unwrap()
    });
    assert!(matches!(result, Err(Failure::Other(message)) if message == "Calculation canceled"));
}

#[test]
fn a_closed_queue_does_not_hide_the_evaluator_failure() {
    let options = test_options(1);
    let model = SearchModel::MaceMetal(PathBuf::from("/absent-reshiki-test-model"));
    let cancel = Cancel::default();
    let mut diagnostic = String::new();
    let result = with_workers(Path::new(""), &model, &options, 2, &cancel, |workers| {
        let start = Structure {
            numbers: vec![14],
            cell_ang: [[0., 2.7, 2.7], [2.7, 0., 2.7], [2.7, 2.7, 0.]],
            positions_ang: vec![[0.; 3]],
        };
        diagnostic = workers
            .submit(start.clone())?
            .recv()
            .unwrap()
            .err()
            .unwrap()
            .to_string();
        let _ = workers.submit(start)?;
        Ok(())
    });
    assert_eq!(result.unwrap_err().to_string(), diagnostic);
    assert!(!cancel.is_cancelled());
}

#[cfg(feature = "pet-native")]
#[test]
#[ignore = "requires the official PET-OAM-L v0.1.1 checkpoint"]
fn pet_parallel_relaxations_match_serial_with_uneven_work() {
    let model = SearchModel::Pet(PetConfig::from_env(None).unwrap());
    let cancel = Cancel::default();
    let relax = |count| {
        let options = Options {
            max_relaxations_per_size: 3,
            steps: 3,
            ..test_options(count)
        };
        with_workers(Path::new(""), &model, &options, 3, &cancel, |workers| {
            let gold = Structure {
                numbers: vec![79],
                cell_ang: [[16., 0., 0.], [0., 17., 0.], [0., 0., 18.]],
                positions_ang: vec![[8.; 3]],
            };
            let silicon = Structure {
                numbers: vec![14, 14],
                cell_ang: [[0., 2.6, 2.6], [2.6, 0., 2.6], [2.6, 2.6, 0.]],
                positions_ang: vec![[0.; 3], [1.3; 3]],
            };
            // Gold converges immediately. The other relaxation has to make
            // progress alone, as does the final one-candidate generation.
            let a = workers.submit(silicon.clone())?;
            let b = workers.submit(gold)?;
            let timeout = std::time::Duration::from_secs(60);
            Ok([
                a.recv_timeout(timeout).unwrap()?,
                b.recv_timeout(timeout).unwrap()?,
                workers.submit(silicon)?.recv_timeout(timeout).unwrap()?,
            ])
        })
        .unwrap()
    };
    let expected = relax(1);
    assert!(expected[0].evaluations > 1);
    assert_eq!(expected[1].evaluations, 1);
    assert_eq!(
        expected[1].input.energy_ev_per_atom,
        expected[1].frame.energy_ev
    );
    assert_eq!(
        expected[1].input.fmax_ev_per_ang,
        expected[1].frame.fmax_ev_per_ang
    );
    for (single, parallel) in expected.iter().zip(relax(2)) {
        assert_eq!(single.evaluations, parallel.evaluations);
        assert_eq!(single.backend, parallel.backend);
        assert_eq!(single.stop, parallel.stop);
        assert_eq!(single.frame.step, parallel.frame.step);
        assert!((single.frame.energy_ev - parallel.frame.energy_ev).abs() < 1e-4);
        assert!((single.frame.fmax_ev_per_ang - parallel.frame.fmax_ev_per_ang).abs() < 1e-4);
        assert!((single.frame.stress_max_gpa - parallel.frame.stress_max_gpa).abs() < 1e-3);
    }
}
