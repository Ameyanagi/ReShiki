//! Warm ML Potential workers reused across consecutive jobs.
//!
//! Starting a worker and loading an MLIP checkpoint costs far more than a small
//! molecule's evaluation. A [`WarmWorker`] keeps one worker open between jobs on
//! the same thread; the worker re-opens each molecule and keeps its loaded model
//! when the checkpoint, device and threads match. [`run_hosted`] shares one warm
//! worker across the app's job threads through a dedicated host thread, because a
//! worker session must stay on the thread that started it.

use crate::Failure;
use crate::run::{self, Completed, Event, Job, Report, Run};
use reshiki_xtb_worker::client::{Cancel, Limits, Session};
use reshiki_xtb_worker::protocol::Hello;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// How long the shared host keeps an idle worker (and its loaded model) alive.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(300);

type Outcome = Result<(Report, Option<String>), Failure>;

/// One reusable worker for consecutive ML Potential jobs on the current thread.
pub struct WarmWorker {
    executable: PathBuf,
    limits: Limits,
    session: Option<(Session, Hello)>,
    /// Upper bound of the worker's CPU time so far (job wall seconds x threads).
    cpu_seconds: f64,
}

impl WarmWorker {
    pub fn new(executable: &Path) -> Self {
        Self {
            executable: executable.to_owned(),
            limits: Limits::default(),
            session: None,
            cpu_seconds: 0.0,
        }
    }

    pub fn executable(&self) -> &Path {
        &self.executable
    }

    /// Whether a worker is open for the next job.
    pub fn is_warm(&self) -> bool {
        self.session.is_some()
    }

    /// [`run::run_with_spin`] on the warm worker, starting one when needed. A failed
    /// or cancelled job retires the worker, and so does nearing its CPU-time limit.
    pub fn run(&mut self, job: Job, cancel: &Cancel, on_event: impl FnMut(Event)) -> Outcome {
        self.execute(job.into(), cancel, on_event)
            .map(Completed::with_spin)
    }

    pub(crate) fn execute(
        &mut self,
        run: Run,
        cancel: &Cancel,
        mut on_event: impl FnMut(Event),
    ) -> Result<Completed, Failure> {
        let (mut session, hello) = match self.session.take() {
            Some(warm) => warm,
            None => {
                self.cpu_seconds = 0.0;
                Session::start(&self.executable, self.limits, cancel)
                    .map_err(run::worker_failure)?
            }
        };
        let threads = f64::from(run.job.threads.max(1));
        let started = Instant::now();
        let outcome = run::run_on(
            &self.executable,
            self.limits,
            &mut session,
            &hello,
            run,
            cancel,
            &mut on_event,
        );
        self.cpu_seconds += started.elapsed().as_secs_f64() * threads;
        // Leave headroom so the CPU limit never ends a later job part way.
        let budget = self.limits.cpu_seconds as f64 / 2.0;
        if outcome.is_ok() && session.is_open() && !cancel.is_cancelled() {
            if self.cpu_seconds < budget {
                self.session = Some((session, hello));
            } else {
                let _ = session.close(cancel);
            }
        }
        outcome
    }
}

struct Request {
    executable: PathBuf,
    run: Run,
    cancel: Cancel,
    replies: Sender<Reply>,
}

enum Reply {
    Event(Event),
    Done(Box<Result<Completed, Failure>>),
}

/// Set while the host runs a job; a second concurrent job runs on its own worker.
static BUSY: AtomicBool = AtomicBool::new(false);

struct ClearBusy;

impl Drop for ClearBusy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

fn host() -> Option<Sender<Request>> {
    static HOST: OnceLock<Mutex<Option<Sender<Request>>>> = OnceLock::new();
    let host = HOST.get_or_init(|| {
        let (sender, requests) = mpsc::channel::<Request>();
        let spawned = thread::Builder::new()
            .name("mlip-warm-host".into())
            .spawn(move || serve(requests));
        Mutex::new(spawned.ok().map(|_| sender))
    });
    host.lock().ok()?.clone()
}

fn serve(requests: mpsc::Receiver<Request>) {
    let mut warm: Option<WarmWorker> = None;
    loop {
        let request = match requests.recv_timeout(IDLE_TIMEOUT) {
            Ok(request) => request,
            Err(RecvTimeoutError::Timeout) => {
                // Release the idle worker and its model memory.
                warm = None;
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        let clear = ClearBusy;
        if warm
            .as_ref()
            .is_some_and(|worker| worker.executable() != request.executable)
        {
            warm = None;
        }
        let worker = warm.get_or_insert_with(|| WarmWorker::new(&request.executable));
        let replies = request.replies.clone();
        let outcome = worker.execute(request.run, &request.cancel, |event| {
            let _ = replies.send(Reply::Event(event));
        });
        drop(clear);
        let _ = request.replies.send(Reply::Done(Box::new(outcome)));
    }
}

/// Runs an ML Potential `job` on the shared warm worker, forwarding its events to
/// `on_event` on the calling thread. Returns the job back when the host is busy
/// with another job or unavailable, for the caller to run on its own worker.
pub fn run_hosted(
    executable: &Path,
    job: Job,
    cancel: &Cancel,
    on_event: &mut impl FnMut(Event),
) -> Result<Outcome, Box<Job>> {
    try_hosted(executable, job.into(), cancel, on_event)
        .map(|outcome| outcome.map(Completed::with_spin))
        .map_err(|run| Box::new(run.job))
}

pub(crate) fn try_hosted(
    executable: &Path,
    run: Run,
    cancel: &Cancel,
    on_event: &mut impl FnMut(Event),
) -> Result<Result<Completed, Failure>, Box<Run>> {
    if BUSY
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Err(Box::new(run));
    }
    let Some(host) = host() else {
        BUSY.store(false, Ordering::Release);
        return Err(Box::new(run));
    };
    let (replies, received) = mpsc::channel();
    let request = Request {
        executable: executable.to_owned(),
        run,
        cancel: cancel.clone(),
        replies,
    };
    if let Err(mpsc::SendError(request)) = host.send(request) {
        BUSY.store(false, Ordering::Release);
        return Err(Box::new(request.run));
    }
    for reply in received {
        match reply {
            Reply::Event(event) => on_event(event),
            Reply::Done(outcome) => return Ok(*outcome),
        }
    }
    Ok(Err(Failure::crashed(
        "the ML Potential worker host stopped unexpectedly",
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_host_returns_the_whole_studio_run_for_a_dedicated_worker() {
        assert!(!BUSY.swap(true, Ordering::AcqRel));
        let _release = ClearBusy;
        let mut job = run::tests::job();
        job.method = reshiki_xtb_worker::protocol::Method::Mlip;
        let run = Run {
            job,
            capture: run::Capture::WithGradients,
        };
        let Err(returned) = try_hosted(Path::new("unused"), run, &Cancel::default(), &mut |_| {
            panic!("the busy host must not emit events")
        }) else {
            panic!("the busy host accepted a second job");
        };
        assert_eq!(returned.capture, run::Capture::WithGradients);
        assert_eq!(returned.job.numbers, [8, 1, 1]);
    }
}
