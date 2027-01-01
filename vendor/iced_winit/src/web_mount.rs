//! ReShiki patch: hand an existing canvas to the next web event loop.
use std::cell::Cell;

pub(crate) struct Mount {
    pub canvas: web_sys::HtmlCanvasElement,
    pub exited: Box<dyn FnOnce(Option<crate::Error>)>,
}

thread_local! {
    static NEXT: Cell<Option<Mount>> = const { Cell::new(None) };
}

/// Call immediately before running the program. The callback runs on
/// `LoopExiting`. Start a replacement only after returning to JavaScript.
pub fn prepare(
    canvas: web_sys::HtmlCanvasElement,
    exited: impl FnOnce(Option<crate::Error>) + 'static,
) {
    NEXT.set(Some(Mount {
        canvas,
        exited: Box::new(exited),
    }));
}

pub(crate) fn take() -> Option<Mount> {
    NEXT.take()
}
