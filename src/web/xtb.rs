//! The host owns the optional xTB worker. The editor owns each request's lifetime.

use super::{HOST, Request, send};
use reshiki_xtb_jobs::{
    Failure,
    run::{Job, Report, decode_report},
};
use wasm_bindgen::{JsCast, prelude::*};
use web_sys::AbortController;

#[derive(Default)]
pub(super) struct Provider {
    generation: u64,
    callback: Option<js_sys::Function>,
    running: Vec<AbortController>,
}

/// Supply a function of (job bytes, AbortSignal) returning a promise of report bytes.
#[wasm_bindgen(js_name = setXtb)]
pub fn set_xtb(callback: Option<js_sys::Function>) {
    let old = HOST.with_borrow_mut(|host| {
        host.xtb.generation += 1;
        host.xtb.callback = callback;
        std::mem::take(&mut host.xtb.running)
    });
    // Aborting calls out to the host, which may call back into the editor.
    for controller in old {
        controller.abort();
    }
    let _ = send(Request::Redraw);
}

pub(crate) fn xtb_available() -> bool {
    HOST.with_borrow(|host| host.xtb.callback.is_some())
}

pub(crate) fn xtb_generation() -> u64 {
    HOST.with_borrow(|host| host.xtb.generation)
}

struct Run {
    controller: AbortController,
    pending: bool,
}

impl Drop for Run {
    fn drop(&mut self) {
        HOST.with_borrow_mut(|host| host.xtb.running.retain(|worker| worker != &self.controller));
        if self.pending {
            self.controller.abort();
        }
    }
}

fn failure(error: JsValue) -> Failure {
    let message = error
        .dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| error.as_string())
        .unwrap_or_else(|| "The browser xTB worker stopped".into());
    Failure::Other(message)
}

pub(crate) fn calculate_xtb(job: Job) -> impl Future<Output = Result<Report, Failure>> {
    // Capture the mount before iced polls the task. A queued job must never
    // pick up a provider installed by the next editor on this page.
    let provider = HOST.with_borrow(|host| {
        (
            host.instance,
            host.xtb.generation,
            host.xtb.callback.clone(),
        )
    });
    async move {
        let (instance, generation, Some(callback)) = provider else {
            return Err(Failure::Other("No browser xTB worker is installed".into()));
        };
        let mut run = Run {
            controller: AbortController::new().map_err(failure)?,
            pending: true,
        };
        HOST.with_borrow_mut(|host| {
            if host.instance != instance || host.xtb.generation != generation {
                return Err(Failure::Other("The xTB provider changed".into()));
            }
            host.xtb.running.push(run.controller.clone());
            Ok(())
        })?;
        let bytes = serde_json::to_vec(&job).map_err(|e| Failure::Other(e.to_string()))?;
        let result = callback
            .call2(
                &JsValue::UNDEFINED,
                &js_sys::Uint8Array::from(bytes.as_slice()),
                &run.controller.signal(),
            )
            .map_err(failure)?;
        let reply = wasm_bindgen_futures::JsFuture::from(js_sys::Promise::resolve(&result)).await;
        run.pending = false;
        if run.controller.signal().aborted() {
            return Err(Failure::Other("The calculation was canceled".into()));
        }
        let bytes = reply
            .map_err(failure)?
            .dyn_into::<js_sys::Uint8Array>()
            .map_err(|_| Failure::crashed("Invalid xTB worker response"))?;
        decode_report(&job, &bytes.to_vec())
    }
}
