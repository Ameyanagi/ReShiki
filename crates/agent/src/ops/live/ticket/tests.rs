use super::*;
use std::collections::BTreeSet;

// Deterministic schedule enumeration. Every step below is one atomic action on
// the real ticket. The waiter's blocking loop is only `step` plus a condvar
// wait, so driving `step` with a fake clock covers it. Each schedule runs on
// a fresh ticket; the waiter may poll between any two other steps.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// The UI claims, just before mutating.
    Take,
    /// The UI writes the claimed reply.
    Reply,
    /// The UI claims and answers in one call (read, receipt, Busy, Stale).
    TakeAndAnswer,
    /// The UI drops its claim without replying (a bug or a panic).
    DropClaim,
    /// The UI drops the ticket unclaimed (app exit, connection purge).
    DropTicket,
    /// The executor cancels the call.
    Cancel,
    /// The clock reaches the deadline.
    Deadline,
    /// The clock passes the end of any grace.
    GraceOver,
    /// The waiter runs one decision.
    Poll,
}

use Step::*;

#[derive(Clone, Copy, Debug)]
enum Ui {
    Edit,
    Answer,
    Panic,
    Drop,
    /// The UI never gets to the ticket before the waiter is done.
    Hold,
}

impl Ui {
    const ALL: [Self; 5] = [
        Self::Edit,
        Self::Answer,
        Self::Panic,
        Self::Drop,
        Self::Hold,
    ];

    fn steps(self) -> &'static [Step] {
        match self {
            Self::Edit => &[Take, Reply],
            Self::Answer => &[TakeAndAnswer],
            Self::Panic => &[Take, DropClaim],
            Self::Drop => &[DropTicket],
            Self::Hold => &[],
        }
    }
}

const CANCEL: [&[Step]; 2] = [&[], &[Cancel]];
const CLOCK: [&[Step]; 3] = [&[], &[Deadline], &[Deadline, GraceOver]];
const EDIT: u32 = 7;

/// Every merge of the three sequences, with an optional poll before each step
/// and at the end. Consecutive polls without a step between them decide the
/// same thing, so one is enough.
fn schedules(seqs: [&[Step]; 3]) -> Vec<Vec<Step>> {
    fn go(
        seqs: [&[Step]; 3],
        at: [usize; 3],
        polled: bool,
        path: &mut Vec<Step>,
        out: &mut Vec<Vec<Step>>,
    ) {
        if !polled {
            path.push(Poll);
            go(seqs, at, true, path, out);
            path.pop();
        }
        if (0..3).all(|i| at[i] == seqs[i].len()) {
            out.push(path.clone());
            return;
        }
        for i in 0..3 {
            if let Some(&step) = seqs[i].get(at[i]) {
                let mut next = at;
                next[i] += 1;
                path.push(step);
                go(seqs, next, false, path, out);
                path.pop();
            }
        }
    }
    let mut out = Vec::new();
    go(seqs, [0; 3], false, &mut Vec::new(), &mut out);
    out
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    Ok,
    Timeout,
    Cancelled,
    UnknownDocument,
    Busy,
    Failed,
    Unconfirmed,
}

struct Run {
    ticket: Option<Ticket<u32>>,
    claim: Option<Claim<u32>>,
    waiter: Waiter<u32>,
    shared: Arc<Shared<u32>>,
    now: Instant,
    deadline: Instant,
    cancel: bool,
    result: Option<Result<u32, OpError>>,
    landed: bool,
    replied: bool,
    replied_before_result: bool,
}

impl Run {
    fn new() -> Self {
        let shared = Shared::new();
        let now = Instant::now();
        let deadline = now + Duration::from_secs(1);
        Self {
            ticket: Some(Ticket(Arc::new(Handle(Arc::clone(&shared))))),
            claim: None,
            waiter: Waiter::new(Arc::clone(&shared), Some(deadline)),
            shared,
            now,
            deadline,
            cancel: false,
            result: None,
            landed: false,
            replied: false,
            replied_before_result: false,
        }
    }

    fn ticket(&self) -> &Ticket<u32> {
        self.ticket.as_ref().expect("the UI still holds the ticket")
    }

    fn poll(&mut self) {
        if self.result.is_some() {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let mut reply = shared.lock();
        self.result = self.waiter.step(&mut reply, self.now, self.cancel);
        if self.result.is_some() {
            self.replied_before_result = self.replied;
        }
    }

    fn run(&mut self, step: Step) {
        match step {
            Take => {
                self.claim = self.ticket().claim();
                self.landed = self.claim.is_some();
            }
            Reply => {
                if let Some(claim) = self.claim.take() {
                    claim.reply(Ok(EDIT));
                    self.replied = true;
                }
            }
            TakeAndAnswer => {
                self.landed = self
                    .ticket()
                    .answer(Err(OpError::new(ErrorKind::Busy, "busy")));
                self.replied = self.landed;
            }
            DropClaim => {
                if self.claim.take().is_some() {
                    self.replied = true;
                }
            }
            DropTicket => self.ticket = None,
            Cancel => self.cancel = true,
            Deadline => self.now = self.deadline,
            GraceOver => self.now = self.deadline + GRACE,
            Poll => self.poll(),
        }
    }

    /// The waiter keeps polling while the clock runs on, as the blocking
    /// loop does.
    fn drain(&mut self) {
        for _ in 0..3 {
            self.poll();
            self.now += GRACE * 2;
        }
    }
}

fn outcome(result: &Result<u32, OpError>) -> Outcome {
    match result {
        Ok(value) => {
            assert_eq!(*value, EDIT);
            Outcome::Ok
        }
        Err(error) => match error.kind {
            ErrorKind::Timeout => Outcome::Timeout,
            ErrorKind::Cancelled => Outcome::Cancelled,
            ErrorKind::UnknownDocument => Outcome::UnknownDocument,
            ErrorKind::Busy => Outcome::Busy,
            ErrorKind::Failed if error.message == unconfirmed().message => Outcome::Unconfirmed,
            ErrorKind::Failed => Outcome::Failed,
            kind => panic!("unexpected {kind:?}"),
        },
    }
}

fn check(ui: Ui, schedule: &[Step], run: &Run) -> Outcome {
    let context = || format!("{ui:?} {schedule:?}");
    let result = run
        .result
        .as_ref()
        .unwrap_or_else(|| panic!("hung: {}", context()));
    let outcome = outcome(result);
    // Exactly one side settled from Pending, and the state says which.
    let state = run.shared.state.load(Ordering::Acquire);
    assert_eq!(run.landed, state == CLAIMED, "{}", context());
    match outcome {
        // The waiter won the CAS: nothing landed and no later claim can.
        Outcome::Timeout | Outcome::Cancelled => {
            assert!(!run.landed, "{}", context());
            assert_eq!(state, ABANDONED, "{}", context());
            if let Some(ticket) = &run.ticket {
                assert!(ticket.claim().is_none(), "{}", context());
            }
            if outcome == Outcome::Cancelled {
                assert!(run.cancel, "{}", context());
            }
        }
        Outcome::UnknownDocument => {
            assert!(!run.landed && run.ticket.is_none(), "{}", context());
        }
        // The claimed reply reaches the caller unchanged.
        Outcome::Ok => assert!(run.landed && matches!(ui, Ui::Edit), "{}", context()),
        Outcome::Busy => assert!(run.landed && matches!(ui, Ui::Answer), "{}", context()),
        Outcome::Failed => assert!(run.landed && matches!(ui, Ui::Panic), "{}", context()),
        // Claimed, then no reply within the grace: never Timeout or success.
        Outcome::Unconfirmed => {
            assert!(run.landed && !run.replied_before_result, "{}", context());
            assert!(
                matches!(ui, Ui::Edit | Ui::Panic),
                "an answer is written with its claim: {}",
                context()
            );
        }
    }
    outcome
}

#[test]
fn every_claim_abandon_interleaving_settles_once() {
    let mut runs = 0;
    for ui in Ui::ALL {
        let mut seen = BTreeSet::new();
        for cancel in CANCEL {
            for clock in CLOCK {
                for schedule in schedules([ui.steps(), cancel, clock]) {
                    let mut run = Run::new();
                    for &step in &schedule {
                        run.run(step);
                    }
                    run.drain();
                    seen.insert(check(ui, &schedule, &run));
                    runs += 1;
                }
            }
        }
        // Both sides of every race happen somewhere in the enumeration.
        let expected: BTreeSet<_> = match ui {
            Ui::Edit => [
                Outcome::Ok,
                Outcome::Timeout,
                Outcome::Cancelled,
                Outcome::Unconfirmed,
            ]
            .into(),
            Ui::Answer => [Outcome::Busy, Outcome::Timeout, Outcome::Cancelled].into(),
            Ui::Panic => [
                Outcome::Failed,
                Outcome::Timeout,
                Outcome::Cancelled,
                Outcome::Unconfirmed,
            ]
            .into(),
            Ui::Drop => [
                Outcome::UnknownDocument,
                Outcome::Timeout,
                Outcome::Cancelled,
            ]
            .into(),
            Ui::Hold => [Outcome::Timeout, Outcome::Cancelled].into(),
        };
        assert_eq!(seen, expected, "{ui:?}");
    }
    assert!(runs > 1000, "{runs} schedules");
}

#[test]
fn claim_before_the_deadline_poll_returns_the_edit() {
    // The UI claims, the waiter expires and loses, then the reply arrives
    // within the grace.
    let mut run = Run::new();
    for step in [Poll, Take, Deadline, Poll, Reply, Poll] {
        run.run(step);
    }
    assert_eq!(run.result.as_ref().map(outcome), Some(Outcome::Ok));
    // Cancelled after the claim: still the edit.
    let mut run = Run::new();
    for step in [Take, Cancel, Poll, Poll, Reply, Poll] {
        run.run(step);
    }
    assert_eq!(run.result.as_ref().map(outcome), Some(Outcome::Ok));
}

#[test]
fn one_clone_claims() {
    let mut run = Run::new();
    let other = run.ticket().clone();
    let claim = other.claim().expect("first claim");
    assert!(run.ticket().claim().is_none());
    assert!(!other.answer(Ok(1)));
    assert!(!run.ticket().is_open());
    assert_eq!(format!("{other:?}"), "Ticket(\"Claimed\")");
    // Dropping one clone does not abandon a claimed ticket.
    drop(other);
    claim.reply(Ok(EDIT));
    run.poll();
    assert_eq!(run.result.as_ref().map(outcome), Some(Outcome::Ok));
}

#[test]
fn a_dropped_clone_keeps_the_ticket_open() {
    let mut run = Run::new();
    drop(run.ticket().clone());
    assert!(run.ticket().is_open());
    run.poll();
    assert!(run.result.is_none());
    run.ticket = None;
    run.poll();
    assert_eq!(
        run.result.as_ref().map(outcome),
        Some(Outcome::UnknownDocument)
    );
}

// The blocking `call`: bounded enqueue and real threads.

type Message = Ticket<u32>;

fn expired() -> Option<Instant> {
    Some(Instant::now() - Duration::from_millis(1))
}

fn soon() -> Option<Instant> {
    Some(Instant::now() + Duration::from_millis(50))
}

fn kind(result: Result<u32, OpError>) -> ErrorKind {
    result.expect_err("an error").kind
}

#[test]
fn cancel_before_enqueue_sends_nothing() {
    let (sender, mut receiver) = mpsc::channel::<Message>(1);
    let cancel = CancelToken::default();
    cancel.cancel();
    assert_eq!(
        kind(call(&sender, &cancel, None, |ticket| ticket)),
        ErrorKind::Cancelled
    );
    assert!(receiver.try_recv().is_err());
}

#[test]
fn deadline_before_enqueue_sends_nothing() {
    let (sender, mut receiver) = mpsc::channel::<Message>(1);
    let cancel = CancelToken::default();
    assert_eq!(
        kind(call(&sender, &cancel, expired(), |ticket| ticket)),
        ErrorKind::Timeout
    );
    assert!(receiver.try_recv().is_err());
}

#[test]
fn a_full_queue_is_bounded_by_the_deadline_and_cancel() {
    let (sender, mut receiver) = mpsc::channel::<Message>(1);
    // A ticket the UI never reads fills the queue.
    sender
        .try_send(Ticket(Arc::new(Handle(Shared::new()))))
        .unwrap();
    let cancel = CancelToken::default();
    assert_eq!(
        kind(call(&sender, &cancel, soon(), |ticket| ticket)),
        ErrorKind::Timeout
    );
    let stopper = cancel.clone();
    let canceller = thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        stopper.cancel();
    });
    assert_eq!(
        kind(call(&sender, &cancel, None, |ticket| ticket)),
        ErrorKind::Cancelled
    );
    canceller.join().unwrap();
    // Neither call ever queued its ticket.
    receiver.try_recv().unwrap();
    assert!(receiver.try_recv().is_err());
}

#[test]
fn a_kept_clone_cannot_claim_after_an_early_timeout_or_cancel() {
    let (sender, mut receiver) = mpsc::channel::<Message>(1);
    let kept = std::sync::Mutex::new(None);
    let keep = |ticket: Ticket<u32>| {
        *kept.lock().unwrap() = Some(ticket.clone());
        ticket
    };
    let cancel = CancelToken::default();
    assert_eq!(
        kind(call(&sender, &cancel, expired(), keep)),
        ErrorKind::Timeout
    );
    assert!(kept.lock().unwrap().take().unwrap().claim().is_none());
    cancel.cancel();
    assert_eq!(
        kind(call(&sender, &cancel, None, keep)),
        ErrorKind::Cancelled
    );
    assert!(kept.lock().unwrap().take().unwrap().claim().is_none());
    assert!(receiver.try_recv().is_err());
}

#[test]
fn a_kept_clone_cannot_claim_after_a_closed_queue() {
    let (sender, receiver) = mpsc::channel::<Message>(1);
    drop(receiver);
    let kept = std::sync::Mutex::new(None);
    let keep = |ticket: Ticket<u32>| {
        *kept.lock().unwrap() = Some(ticket.clone());
        ticket
    };
    assert_eq!(
        kind(call(&sender, &CancelToken::default(), None, keep)),
        ErrorKind::UnknownDocument
    );
    assert!(kept.lock().unwrap().take().unwrap().claim().is_none());
}

#[test]
fn a_full_queue_that_drains_before_the_deadline_still_takes_the_request() {
    let (sender, mut receiver) = mpsc::channel::<Message>(1);
    sender
        .try_send(Ticket(Arc::new(Handle(Shared::new()))))
        .unwrap();
    let ui = thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        drop(receiver.blocking_recv());
        let ticket = receiver.blocking_recv().unwrap();
        ticket.answer(Ok(7));
    });
    let deadline = Some(Instant::now() + Duration::from_secs(2));
    assert_eq!(
        call(&sender, &CancelToken::default(), deadline, |ticket| ticket).unwrap(),
        7
    );
    ui.join().unwrap();
}

#[test]
fn a_closed_queue_is_unknown_document() {
    let (sender, receiver) = mpsc::channel::<Message>(1);
    drop(receiver);
    assert_eq!(
        kind(call(&sender, &CancelToken::default(), None, |ticket| {
            ticket
        })),
        ErrorKind::UnknownDocument
    );
}

/// Runs `call` on its own thread and the UI side on this one.
fn spawn_call(
    deadline: Option<Instant>,
) -> (
    mpsc::Receiver<Message>,
    CancelToken,
    thread::JoinHandle<Result<u32, OpError>>,
) {
    let (sender, receiver) = mpsc::channel::<Message>(4);
    let cancel = CancelToken::default();
    let token = cancel.clone();
    let handle = thread::spawn(move || call(&sender, &token, deadline, |ticket| ticket));
    (receiver, cancel, handle)
}

#[test]
fn a_claimed_reply_round_trips() {
    let (mut receiver, _cancel, caller) = spawn_call(None);
    let ticket = receiver.blocking_recv().unwrap();
    assert!(ticket.is_open());
    ticket.claim().unwrap().reply(Ok(EDIT));
    assert_eq!(caller.join().unwrap().unwrap(), EDIT);
}

#[test]
fn the_deadline_wins_over_a_late_claim() {
    // The request keeps a clone, as the app's message may. Whether the deadline
    // passes before or after the enqueue, the clone must not claim afterwards.
    let (sender, _receiver) = mpsc::channel::<Message>(4);
    let mut kept = None;
    let result = call(
        &sender,
        &CancelToken::default(),
        soon(),
        |ticket: Message| {
            kept = Some(ticket.clone());
            ticket
        },
    );
    assert_eq!(kind(result), ErrorKind::Timeout);
    let ticket = kept.unwrap();
    assert!(!ticket.is_open());
    assert!(ticket.claim().is_none());
    assert!(!ticket.answer(Ok(EDIT)));
}

#[test]
fn cancel_during_the_wait_wins_over_a_late_claim() {
    let (mut receiver, cancel, caller) = spawn_call(None);
    let ticket = receiver.blocking_recv().unwrap();
    cancel.cancel();
    assert_eq!(kind(caller.join().unwrap()), ErrorKind::Cancelled);
    assert!(ticket.claim().is_none());
}

#[test]
fn cancel_after_the_claim_returns_the_edit() {
    let (mut receiver, cancel, caller) = spawn_call(None);
    let ticket = receiver.blocking_recv().unwrap();
    let claim = ticket.claim().unwrap();
    cancel.cancel();
    // The waiter has seen the cancel and lost the race by now.
    thread::sleep(POLL * 3);
    claim.reply(Ok(EDIT));
    assert_eq!(caller.join().unwrap().unwrap(), EDIT);
}

#[test]
fn a_claim_before_the_caller_gives_up_returns_its_reply() {
    // The claim wins the settle, so the expired caller returns the reply, not
    // Timeout. claim_before_the_deadline_poll_returns_the_edit covers a reply
    // that arrives during the grace.
    let (sender, _receiver) = mpsc::channel::<Message>(4);
    let result = call(
        &sender,
        &CancelToken::default(),
        expired(),
        |ticket: Message| {
            ticket.claim().unwrap().reply(Ok(EDIT));
            ticket
        },
    );
    assert_eq!(result.unwrap(), EDIT);
}

#[test]
fn a_dropped_ticket_or_claim_ends_the_wait() {
    let (mut receiver, _cancel, caller) = spawn_call(None);
    drop(receiver.blocking_recv().unwrap());
    assert_eq!(kind(caller.join().unwrap()), ErrorKind::UnknownDocument);

    let (mut receiver, _cancel, caller) = spawn_call(None);
    let ticket = receiver.blocking_recv().unwrap();
    drop(ticket.claim().unwrap());
    let error = caller.join().unwrap().unwrap_err();
    assert_eq!(error.kind, ErrorKind::Failed);
    assert_eq!(error.message, "ReShiki stopped before answering");

    // The app exits with the request still queued.
    let (receiver, _cancel, caller) = spawn_call(None);
    while receiver.is_empty() {
        thread::yield_now();
    }
    drop(receiver);
    assert_eq!(kind(caller.join().unwrap()), ErrorKind::UnknownDocument);
}
