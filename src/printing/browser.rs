//! The browser's own print dialog for a prepared PDF. A hidden iframe shows a
//! same-origin `blob:` URL; the page's PDF viewer prints it. Browsers do not
//! report whether the person printed, so success means the dialog was handed
//! the document. At most one job is kept alive, until `afterprint`, the next
//! print, or a fallback timer, because many viewers print asynchronously.
use super::{Outcome, Prepared};
use std::cell::{Cell, RefCell};
use wasm_bindgen::{JsCast, prelude::*};
use wasm_bindgen_futures::JsFuture;
use web_sys::{EventTarget, HtmlElement, HtmlIFrameElement, Url, Window};

const LOAD_MS: i32 = 30_000;
/// A dialog left open longer than this loses its document in some browsers.
const KEEP_MS: i32 = 10 * 60_000;
const FAILED: &str = "The browser could not open its print dialog.";
const CANCELLED: &str = "The print was canceled before the browser's dialog opened.";

thread_local! {
    static ACTIVE: RefCell<Option<(u64, Job)>> = const { RefCell::new(None) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
}

type Listener = (EventTarget, &'static str, Closure<dyn FnMut()>);

/// Everything one print job owns. Dropping it releases these resources.
struct Job {
    window: Window,
    frame: HtmlIFrameElement,
    /// The deepest focused element when printing started, inside open shadow
    /// roots too, such as the editor's input method field.
    previous_focus: Option<HtmlElement>,
    url: String,
    listeners: Vec<Listener>,
    timers: Vec<(i32, Closure<dyn FnMut()>)>,
    /// Rejects the wait for the frame's load, so a cancelled print settles.
    cancel: js_sys::Function,
}
impl Job {
    fn listen(&mut self, target: EventTarget, kind: &'static str, f: Closure<dyn FnMut()>) {
        if target
            .add_event_listener_with_callback(kind, f.as_ref().unchecked_ref())
            .is_ok()
        {
            self.listeners.push((target, kind, f));
        }
    }
    fn after(&mut self, ms: i32, f: Closure<dyn FnMut()>) -> Result<(), String> {
        let handle = self
            .window
            .set_timeout_with_callback_and_timeout_and_arguments_0(f.as_ref().unchecked_ref(), ms)
            .map_err(|_| FAILED)?;
        self.timers.push((handle, f));
        Ok(())
    }
}
impl Drop for Job {
    fn drop(&mut self) {
        // A settled load ignores this.
        let _ = self.cancel.call0(&JsValue::NULL);
        for (handle, _) in &self.timers {
            self.window.clear_timeout_with_handle(*handle);
        }
        for (target, kind, f) in &self.listeners {
            let _ = target.remove_event_listener_with_callback(kind, f.as_ref().unchecked_ref());
        }
        // Focus goes back only from the print frame, or from nowhere, so focus
        // the person moved elsewhere meanwhile stays.
        if let Some(previous) = &self.previous_focus
            && previous.is_connected()
            && let Some(doc) = self.window.document()
            && doc.active_element().is_none_or(|current| {
                current.is_same_node(Some(&self.frame))
                    || doc
                        .body()
                        .is_some_and(|body| current.is_same_node(Some(&body)))
            })
        {
            let _ = previous.focus();
        }
        self.frame.remove();
        let _ = Url::revoke_object_url(&self.url);
    }
}

/// Take job `id` out, if it is still the open one.
fn take(id: u64) -> Option<Job> {
    ACTIVE.with(|active| {
        let mut active = active.borrow_mut();
        if active.as_ref().is_some_and(|(current, _)| *current == id) {
            active.take().map(|(_, job)| job)
        } else {
            None
        }
    })
}

/// Drop job `id` from a later task, so no closure is freed while it runs.
fn release(id: u64) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let clear = Closure::once_into_js(move || drop(take(id)));
    let _ = window.set_timeout_with_callback(clear.unchecked_ref());
}

/// Drops job `id` when `show_dialog` ends, or is dropped, before the handoff.
struct Pending(u64);
impl Drop for Pending {
    fn drop(&mut self) {
        drop(take(self.0));
    }
}

/// Release an open or loading print handoff on editor teardown or on the next
/// print; a `show_dialog` still waiting for the frame then returns at once.
pub fn close_dialog() {
    drop(ACTIVE.with(|active| active.borrow_mut().take()));
}

pub async fn show_dialog(job: Prepared) -> Result<Outcome, String> {
    close_dialog();
    let window = web_sys::window().ok_or(FAILED)?;
    let navigator = window.navigator();
    if js_sys::Reflect::get(&navigator, &"pdfViewerEnabled".into()).ok() == Some(JsValue::FALSE) {
        return Err(
            "This browser does not show PDFs, so it cannot print them. Export a page PDF instead."
                .into(),
        );
    }
    let document = window.document().ok_or(FAILED)?;
    let body = document.body().ok_or(FAILED)?;
    let options = web_sys::BlobPropertyBag::new();
    options.set_type("application/pdf");
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(job.pdf.as_slice()));
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options)
        .map_err(|_| FAILED)?;
    let url = Url::create_object_url_with_blob(&blob).map_err(|_| FAILED)?;
    let frame: HtmlIFrameElement = match document
        .create_element("iframe")
        .ok()
        .and_then(|element| element.dyn_into().ok())
    {
        Some(frame) => frame,
        None => {
            let _ = Url::revoke_object_url(&url);
            return Err(FAILED.into());
        }
    };
    let mut settle = None;
    let loaded = js_sys::Promise::new(&mut |resolve, reject| settle = Some((resolve, reject)));
    // Awaited from here on, so a rejection is never unhandled.
    let loaded = JsFuture::from(loaded);
    let (resolve, reject) = settle.ok_or(FAILED)?;
    // From here on, dropping `active` (an error, or a cancelled task) cleans up.
    let mut active = Job {
        window: window.clone(),
        frame: frame.clone(),
        previous_focus: document.active_element().and_then(|mut el| {
            while let Some(focused) = el.shadow_root().and_then(|root| root.active_element()) {
                el = focused;
            }
            el.dyn_into().ok()
        }),
        url,
        listeners: Vec::new(),
        timers: Vec::new(),
        cancel: reject.clone(),
    };
    // Chrome does not print a PDF from a `display: none` frame. The CSSOM
    // works under a page's strict style-src, unlike a style attribute.
    frame.style().set_css_text(
        "visibility: hidden; position: fixed; right: 0; bottom: 0; width: 0; height: 0; border: 0",
    );
    let _ = frame.set_attribute("aria-hidden", "true");
    let _ = frame.set_attribute("tabindex", "-1");
    frame.set_title(&job.title);
    active.listen(
        frame.clone().into(),
        "load",
        Closure::new(move || {
            let _ = resolve.call0(&JsValue::NULL);
        }),
    );
    // A blocked frame (for example by a page's frame-src policy) may never load.
    active.after(
        LOAD_MS,
        Closure::new(move || {
            let _ = reject.call0(&JsValue::NULL);
        }),
    )?;
    frame.set_src(&active.url);
    body.append_child(&frame).map_err(|_| FAILED)?;

    // Open while loading, so teardown or the next print can close it.
    let id = NEXT.with(|next| {
        next.set(next.get() + 1);
        next.get()
    });
    ACTIVE.with(|slot| *slot.borrow_mut() = Some((id, active)));
    let pending = Pending(id);
    let loaded = loaded.await;
    // Closed or replaced meanwhile: another job may be open, so this one
    // neither focuses nor prints.
    let mut active = take(id).ok_or(CANCELLED)?;
    loaded.map_err(|_| FAILED)?;

    // A blocked or failed navigation leaves a frame that is not same-origin.
    let view = frame.content_window().ok_or(FAILED)?;
    active.listen(
        view.clone().into(),
        "afterprint",
        Closure::new(move || release(id)),
    );
    active.after(KEEP_MS, Closure::new(move || release(id)))?;
    ACTIVE.with(|slot| *slot.borrow_mut() = Some((id, active)));
    let _ = view.focus();
    // On failure `pending` closes the job.
    view.print().map_err(|_| FAILED)?;
    // A synchronous dialog has already closed; an asynchronous one still needs
    // the frame, which `afterprint`, the fallback timer or `close_dialog`
    // releases.
    std::mem::forget(pending);
    Ok(Outcome { completed: true })
}
