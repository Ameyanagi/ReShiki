//! Adapt the blocking TS search to the app's iced task stream.

use super::Request;
use crate::app::xtb::state::Failure;
use iced::futures::{Stream, channel::mpsc};
use reshiki::science::Launch;
use reshiki::ts_search::{self, ThermoScope};
use reshiki_xtb_worker::client::Cancel;
use std::{ops::ControlFlow, sync::Arc};

pub(super) use reshiki::ts_search::Event as Progress;
#[cfg(test)]
pub(super) use reshiki::ts_search::{Discovered, DiscoveredEdge, DiscoveredGap, worker_open};
pub(super) use reshiki::ts_search::{Report, SearchPath, bohr};

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Progress(Progress),
    Done(Result<Arc<Report>, Failure>),
}

pub(super) fn start(
    launch: Launch,
    request: Request,
    drawn_bonds: Vec<(u64, u64)>,
    path: SearchPath,
    cancel: Cancel,
) -> impl Stream<Item = Event> + Send + 'static {
    start_with_scope(
        launch,
        request,
        drawn_bonds,
        path,
        cancel,
        ThermoScope::Endpoints,
    )
}

pub(super) fn start_scheme(
    launch: Launch,
    request: Request,
    drawn_bonds: Vec<(u64, u64)>,
    path: SearchPath,
    cancel: Cancel,
) -> impl Stream<Item = Event> + Send + 'static {
    start_with_scope(
        launch,
        request,
        drawn_bonds,
        path,
        cancel,
        ThermoScope::SaddleOnly,
    )
}

fn start_with_scope(
    launch: Launch,
    request: Request,
    drawn_bonds: Vec<(u64, u64)>,
    path: SearchPath,
    cancel: Cancel,
    thermo: ThermoScope,
) -> mpsc::UnboundedReceiver<Event> {
    let (tx, rx) = mpsc::unbounded();
    let events = tx.clone();
    let thread = std::thread::Builder::new()
        .name("xtb-ts-run".into())
        .spawn(move || {
            let request = ts_search::Request {
                level: request.level(),
                mlip: request.mlip,
                plan: request.plan,
                drawings: request.drawings,
                free_energy: request.free_energy,
                images: request.images,
                placed_hydrogens: request.placed_hydrogens,
            };
            let progress = events.clone();
            let result = ts_search::run(
                &launch,
                &request,
                &drawn_bonds,
                path,
                &cancel,
                move |event| {
                    let closed = match event {
                        Some(event) => progress.unbounded_send(Event::Progress(event)).is_err(),
                        None => progress.is_closed(),
                    };
                    if closed {
                        ControlFlow::Break(())
                    } else {
                        ControlFlow::Continue(())
                    }
                },
                thermo,
            );
            let _ = events.unbounded_send(Event::Done(result.map(Arc::new)));
            events.close_channel();
        });
    if let Err(error) = thread {
        let _ = tx.unbounded_send(Event::Done(Err(Failure::Other(error.to_string()))));
        tx.close_channel();
    }
    rx
}
