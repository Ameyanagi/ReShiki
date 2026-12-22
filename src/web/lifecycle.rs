//! A WebAssembly instance can run one winit loop at a time. The loop releases
//! its page listeners and creation guard after sending LoopExiting.
use super::{HOST, error, js, oneshot};
use std::cell::{Cell, RefCell};
use wasm_bindgen::{JsCast, prelude::*};

thread_local! {
    static STARTING: Cell<bool> = const { Cell::new(false) };
    static EXIT: Cell<Option<oneshot::Receiver<()>>> = const { Cell::new(None) };
    // A panic can occur while HOST is borrowed.
    static CRASH: RefCell<Option<js_sys::Function>> = const { RefCell::new(None) };
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

pub(super) struct Reservation;
impl Drop for Reservation {
    fn drop(&mut self) {
        STARTING.set(false);
    }
}

/// Tear down a live editor before winit's `pagehide` listener exits the loop
/// on a non-persisted page unload, so unloading does not trigger a false crash.
/// Persisted `pagehide` events keep the editor alive for back/forward cache.
pub(super) fn watch_page_hide() {
    let hide = Closure::<dyn FnMut(web_sys::Event)>::new(|event: web_sys::Event| {
        if event
            .dyn_ref::<web_sys::PageTransitionEvent>()
            .is_some_and(|event| event.persisted())
        {
            return;
        }
        if !FAILED.get() && HOST.with_borrow(|host| host.requests.is_some()) {
            let _ = super::destroy();
        }
    });
    if let Some(window) = web_sys::window() {
        let _ = window.add_event_listener_with_callback_and_bool(
            "pagehide",
            hide.as_ref().unchecked_ref(),
            true,
        );
    }
    hide.forget();
}

pub(super) fn check_failed() -> Result<(), JsError> {
    if FAILED.get() {
        return Err(js(
            "The editor stopped unexpectedly. Reload the page to restart it.",
        ));
    }
    Ok(())
}

pub(super) async fn reserve() -> Result<Reservation, JsError> {
    check_failed()?;
    if HOST.with_borrow(|host| host.requests.is_some()) || STARTING.replace(true) {
        return Err(js(
            "ReShiki is already mounted on this page. Use an iframe for another editor.",
        ));
    }
    let reservation = Reservation;
    if let Some(exit) = EXIT.take() {
        let _ = exit.await;
    }
    check_failed()?;
    Ok(reservation)
}

pub(super) fn attach(canvas: web_sys::HtmlCanvasElement, instance: u64) {
    let (tx, rx) = oneshot::channel();
    EXIT.set(Some(rx));
    iced_winit::web_mount::prepare(canvas, move |failure| {
        let live = HOST.with_borrow(|host| host.instance == instance && host.requests.is_some());
        if live {
            let message = match failure {
                Some(reason) => reason.to_string(),
                None => "The editor window stopped unexpectedly".into(),
            };
            super::teardown();
            crash(&message);
        }
        let _ = tx.send(());
    });
}

/// Report a fatal editor error once. A trapped module cannot be reused.
#[wasm_bindgen(js_name = onCrash)]
pub fn on_crash(callback: Option<js_sys::Function>) {
    CRASH.set(callback);
}

pub(super) fn crash(message: &str) {
    error(message);
    if !FAILED.replace(true)
        && let Some(callback) = CRASH.take()
    {
        let _ = callback.call1(&JsValue::NULL, &message.into());
    }
}
