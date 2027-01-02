//! One model serves independent crystal relaxations. Each relaxation has
//! at most one outstanding request and can finish without its peers.
use super::*;
use std::{
    sync::{OnceLock, mpsc},
    thread::{Builder, Scope},
    time::{Duration, Instant},
};

struct Request {
    structure: Structure,
    reply: mpsc::Sender<Result<Point, Failure>>,
}

#[derive(Clone)]
pub(crate) struct PetBatch {
    requests: mpsc::SyncSender<Request>,
    pub(in crate::periodic) backend: &'static str,
}

impl PetBatch {
    pub(crate) fn start<'scope>(
        scope: &'scope Scope<'scope, '_>,
        config: &'scope PetConfig,
        workers: usize,
        cancel: &'scope Cancel,
        failed: &'scope OnceLock<Failure>,
    ) -> Result<Self, Failure> {
        let (requests, rx) = mpsc::sync_channel(workers);
        Builder::new()
            .name("pet-gradients".into())
            .spawn_scoped(scope, move || serve(rx, config, workers, cancel, failed))
            .map_err(|e| Failure::Other(e.to_string()))?;
        Ok(Self {
            requests,
            backend: config.backend(),
        })
    }

    pub(in crate::periodic) fn evaluate(
        &self,
        numbers: &[u8],
        positions: &[[f64; 3]],
        cell: Mat3,
        cancel: &Cancel,
    ) -> Result<Point, Failure> {
        if cancel.is_cancelled() {
            return Err(canceled());
        }
        let (reply, rx) = mpsc::channel();
        let request = Request {
            structure: Structure {
                numbers: numbers.to_vec(),
                positions_ang: positions.to_vec(),
                cell_ang: cell,
            },
            reply,
        };
        self.requests
            .send(request)
            .map_err(|_| Failure::crashed("PET gradient worker stopped"))?;
        rx.recv()
            .map_err(|_| Failure::crashed("Missing PET gradient result"))?
    }
}

fn serve(
    rx: mpsc::Receiver<Request>,
    config: &PetConfig,
    workers: usize,
    cancel: &Cancel,
    failed: &OnceLock<Failure>,
) {
    let mut loaded = None;
    let mut pending = None;
    while let Some(first) = pending.take().or_else(|| rx.recv().ok()) {
        // A sibling or the coordinator may have aborted while this request
        // waited behind an earlier batch.
        if let Some(error) = failed.get() {
            let _ = first.reply.send(Err(error.clone()));
            continue;
        }
        // Open on the owner thread, only when work arrives. If loading fails,
        // every waiting relaxation receives the original diagnostic.
        let model = match loaded.get_or_insert_with(|| config.load(cancel)) {
            Ok(model) => model,
            Err(error) => {
                let _ = first.reply.send(Err(error.clone()));
                continue;
            }
        };
        let deadline = Instant::now() + Duration::from_micros(200);
        let mut atoms = first.structure.numbers.len();
        let mut batch = vec![first];
        while batch.len() < workers && atoms < BATCH_ATOMS {
            let Ok(next) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            else {
                break;
            };
            atoms += next.structure.numbers.len();
            if atoms > BATCH_ATOMS {
                pending = Some(next);
                break;
            }
            batch.push(next);
        }

        let frames: Vec<_> = batch.iter().map(|r| frame(&r.structure)).collect();
        match run(cancel, || model.evaluate_batch(&frames)) {
            Ok(points) => {
                for (request, point) in batch.iter().zip(points) {
                    let _ = request.reply.send(Ok(point.into()));
                }
            }
            Err(Failure::AtomOverlap(_)) if batch.len() > 1 => {
                // A rejected trial must not discard a sibling's valid step.
                for (request, frame) in batch.iter().zip(frames) {
                    let point = run(cancel, || model.evaluate(frame)).map(Point::from);
                    let _ = request.reply.send(point);
                }
            }
            Err(error) => {
                for request in batch {
                    let _ = request.reply.send(Err(error.clone()));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enqueue(
        tx: &mpsc::SyncSender<Request>,
        distance: f64,
    ) -> mpsc::Receiver<Result<Point, Failure>> {
        let (reply, rx) = mpsc::channel();
        tx.send(Request {
            structure: Structure {
                numbers: vec![8, 8],
                positions_ang: vec![[0.; 3], [distance, 0., 0.]],
                cell_ang: [[16., 0., 0.], [0., 17., 0.], [0., 0., 18.]],
            },
            reply,
        })
        .unwrap();
        rx
    }

    #[test]
    fn failed_load_reaches_every_waiter_and_shutdown_needs_no_work() {
        let config = PetConfig {
            optimizer: PetOptimizer::Auto,
            checkpoint: PathBuf::from("/absent-reshiki-test-pet.ckpt"),
            metal: false,
            reuse_sites: true,
        };
        let cancel = Cancel::default();
        let failed = OnceLock::new();
        std::thread::scope(|scope| {
            let batch = PetBatch::start(scope, &config, 4, &cancel, &failed).unwrap();
            let a = enqueue(&batch.requests, 1.2);
            let b = enqueue(&batch.requests, 1.3);
            for reply in [a, b] {
                let result = reply.recv_timeout(Duration::from_secs(5)).unwrap();
                assert!(
                    matches!(result, Err(Failure::Other(e)) if e.contains("absent-reshiki-test-pet"))
                );
            }
            drop(batch);
            let batch = PetBatch::start(scope, &config, 4, &cancel, &failed).unwrap();
            failed.set(Failure::Other("aborted".into())).unwrap();
            let reply = enqueue(&batch.requests, 1.2);
            let result = reply.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(matches!(result, Err(Failure::Other(e)) if e == "aborted"));
            drop(PetBatch::start(scope, &config, 4, &cancel, &failed).unwrap());
        });
    }

    #[test]
    #[ignore = "requires the official PET-OAM-L v0.1.1 checkpoint"]
    fn one_overlapping_cell_does_not_reject_its_batch_peers() {
        // Queue both before starting the evaluator to guarantee a mixed batch.
        let (tx, rx) = mpsc::sync_channel(2);
        let bad = enqueue(&tx, 16.);
        let good = enqueue(&tx, 1.235);
        drop(tx);
        serve(
            rx,
            &PetConfig::from_env(None).unwrap(),
            2,
            &Cancel::default(),
            &OnceLock::new(),
        );
        assert!(matches!(bad.recv().unwrap(), Err(Failure::AtomOverlap(_))));
        let point = good.recv().unwrap().unwrap();
        assert!((point.energy_ev + 9.70569611).abs() < 1e-4);
        assert_eq!(point.forces_ev_per_ang.len(), 2);
        assert!(point.stress_gpa.is_some());
    }
}
