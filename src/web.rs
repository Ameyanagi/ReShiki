//! The editor in the browser. A page calls `mount` with an element to start
//! the editor in it, then loads, saves and exports the drawing in front and
//! hears about its edits through the functions below. The npm package
//! (packages/editor) wraps them as an editor handle.
//!
//! The page and the editor share one thread. Requests reach the app through
//! a channel its subscription drains; drawings come back through one-shot
//! replies, and edits are reported after each update.
use crate::app::{App, Front, Message};
use iced::futures::{
    StreamExt,
    channel::{mpsc, oneshot},
    stream,
};
use iced::{Subscription, Task};
use reshiki::{document::Document, engine::LocalEngine, formats};
use std::{cell::RefCell, collections::HashMap, path::Path, rc::Rc};
use wasm_bindgen::{JsCast, prelude::*};

mod ime;
mod lifecycle;
mod storage;
mod xtb;
pub(crate) use xtb::{calculate_xtb, xtb_available, xtb_generation};

/// Remove recovery copies only after the browser's durable transaction succeeds.
pub(crate) async fn discard_recovery(
    candidates: &[reshiki::recovery::Candidate],
) -> Result<Vec<std::path::PathBuf>, String> {
    storage::discard_recovery(candidates)
        .await
        .map_err(|reason| {
            error(&format!("Recovery discard failed: {reason}"));
            "The browser could not finish deleting recovery drafts. Review them and try again"
                .into()
        })
}

pub(crate) async fn refresh_recovery_owners() -> Result<(), String> {
    storage::refresh_recovery_owners().await.map_err(|reason| {
        error(&format!("Recovery ownership query failed: {reason}"));
        "The recovery drafts are still available".into()
    })
}

/// What the page asks of the running editor.
#[derive(Debug, Clone)]
pub(crate) enum Request {
    /// Replace the drawing in front, named `name` when given, answering the
    /// page's `load` if it waits.
    Load {
        doc: Box<Document>,
        warnings: Vec<String>,
        name: Option<String>,
        ticket: Option<LoadTicket>,
    },
    /// Hand the tab with this host ID, or else the one in front, to the
    /// waiting reply with this number.
    Snapshot(u64, Option<String>),
    /// The page saved the tab with this host ID, or else the one in front,
    /// at this revision, or as it stands; answer this reply.
    MarkSaved {
        reply: u64,
        tab: Option<String>,
        revision: Option<String>,
    },
    /// Name the drawing in front as `load` would, for a `mount` with a name
    /// and no data.
    Name(String),
    /// Undo in the tab in front, or redo, and answer this reply.
    Step { reply: u64, redo: bool },
    /// The system changed to a dark interface, or a light one, for a `mount`
    /// that follows it.
    Theme(bool),
    /// Hand the open tabs, as `documents` lists them, to this reply.
    Documents(u64),
    /// Hand the drawing in front to this reply, for a load asked before the
    /// editor first updated.
    Front(u64),
    /// Stop the editor.
    Close,
    /// Draw again, as after a font arrives.
    Redraw,
    /// Add fonts kept from earlier visits, by SHA-256, which text needs.
    AddFonts(Vec<(String, Vec<u8>)>),
    /// A file in browser storage changed under the app: another tab kept a
    /// change, or one of this tab's own was not kept, with why.
    Stored {
        key: String,
        failure: Option<String>,
    },
    /// This many files are dragged over the editor, or none once they leave.
    /// Browsers name dragged files only when they are dropped.
    Drag(usize),
    /// Files dropped on the editor, before they are read, so the import
    /// belongs to the drawing they were dropped on.
    Drop(Vec<web_sys::File>),
}

/// A load the page waits on: the reply to answer, which `load` call it was,
/// and the drawing in front when it was asked for, which it may replace.
#[derive(Debug, Clone)]
pub(crate) struct LoadTicket {
    pub(crate) reply: u64,
    pub(crate) load: u64,
    pub(crate) front: Front,
    /// Refuse to replace a drawing with unsaved changes or an open draft.
    pub(crate) protect_unsaved: bool,
}

/// What the app hands a waiting call.
#[derive(Debug)]
pub(crate) enum Reply {
    Done,
    Doc(Box<Document>),
    Documents(String),
    Front(Front),
}

type DragListener = Closure<dyn FnMut(web_sys::DragEvent)>;
type ThemeListener = Closure<dyn FnMut()>;

/// All dirty tabs share one place in the drawing worker queue. Each mount
/// owns a fresh queue so a task scheduled before destroy cannot join the next.
#[derive(Default)]
pub(crate) struct RecoveryWrites {
    pub(crate) turn: tokio::sync::Mutex<()>,
    pub(crate) cancel: reshiki::browser_worker::Cancel,
}

pub(crate) fn recovery_writes() -> Rc<RecoveryWrites> {
    HOST.with_borrow(|host| Rc::clone(&host.recovery_writes))
}

#[derive(Default)]
struct Host {
    /// Distinguishes work still in flight when the page replaces an editor.
    instance: u64,
    requests: Option<mpsc::UnboundedSender<Request>>,
    /// Until the app's subscription takes it.
    receiver: Option<mpsc::UnboundedReceiver<Request>>,
    replies: HashMap<u64, oneshot::Sender<Result<Reply, String>>>,
    next_reply: u64,
    /// How many times the page has called `load`; only the latest lands.
    loads: u64,
    /// Cancels the latest in-flight `load` parse on supersession or teardown.
    load_cancel: Option<(u64, reshiki::browser_worker::Cancel)>,
    recovery_writes: Rc<RecoveryWrites>,
    xtb: xtb::Provider,
    /// The drawing in front as of the last update.
    front: Option<Front>,
    on_tab_change: Option<js_sys::Function>,
    exports: HashMap<u64, reshiki::browser_worker::Cancel>,
    on_change: Option<js_sys::Function>,
    /// Save and Open hand drawings to the page in place of downloads and the
    /// file chooser, once it sets these.
    on_save: Option<js_sys::Function>,
    on_open: Option<js_sys::Function>,
    /// Called with "ja", "ko" or "zh", once for each, the first time text in
    /// that language has characters no loaded font draws.
    on_missing_font: Option<js_sys::Function>,
    /// The languages `on_missing_font` was called with, and whether the
    /// page has finished answering each.
    fonts_asked: Vec<(&'static str, bool)>,
    /// The CJK characters `text_drawn` has looked up, with the font count and
    /// answered requests they were looked up with.
    checked: ((usize, usize), std::collections::HashSet<char>),
    /// The front tab's host ID and revision as of the last update.
    revision: Option<(u64, String)>,
    /// Whether any tab has unsaved changes, as of the last update.
    dirty: bool,
    on_dirty_change: Option<js_sys::Function>,
    /// The window title, `Name • — ReShiki`, as of the last update.
    title: Option<String>,
    on_title_change: Option<js_sys::Function>,
    /// Whether the title becomes the page's `document.title`.
    sync_title: bool,
    /// The listener that trades ⌘ and Control on a Mac, until `destroy`.
    command_key: Option<Closure<dyn FnMut(web_sys::Event)>>,
    /// The clipboard handoff for canvas drawing shortcuts, until `destroy`.
    canvas_paste: Option<PasteListeners>,
    /// The element's file drop listener, until `destroy`.
    drops: Option<(web_sys::Element, DragListener)>,
    /// The system's brightness and its listener, for a `mount` whose theme
    /// follows it, until `destroy`.
    system_theme: Option<(web_sys::MediaQueryList, ThemeListener)>,
    /// The textarea that takes input method text, until `destroy`.
    input_method: Option<ime::InputMethod>,
    /// The mounted editor canvas, until `destroy`.
    canvas: Option<web_sys::HtmlElement>,
    /// The screen reader's copy of the editor status, until `destroy`.
    live_status: Option<web_sys::HtmlElement>,
}

thread_local! {
    static HOST: RefCell<Host> = RefCell::default();
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = console)]
    fn error(message: &str);

    type FileHandle;
    #[wasm_bindgen(method, structural, catch, js_name = queryPermission)]
    async fn query_permission(this: &FileHandle, options: &JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(method, structural, catch, js_name = requestPermission)]
    async fn request_permission(this: &FileHandle, options: &JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(method, structural, catch, js_name = createWritable)]
    async fn create_writable(this: &FileHandle) -> Result<WritableFile, JsValue>;
    #[wasm_bindgen(method, structural, catch, js_name = isSameEntry)]
    async fn is_same_entry(this: &FileHandle, other: &JsValue) -> Result<JsValue, JsValue>;

    type WritableFile;
    #[wasm_bindgen(method, structural, catch)]
    async fn write(this: &WritableFile, bytes: &js_sys::Uint8Array) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(method, structural, catch)]
    async fn close(this: &WritableFile) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(method, structural, catch)]
    async fn abort(this: &WritableFile) -> Result<JsValue, JsValue>;
}

/// Waits until the next frame is drawn, so a busy status shows before work
/// holds the page's thread.
pub(crate) async fn after_paint() {
    for frame in [true, false] {
        let next = js_sys::Promise::new(&mut |resolve, _| {
            let scheduled = web_sys::window().and_then(|window| match frame {
                true => window.request_animation_frame(&resolve).ok().map(drop),
                false => window.set_timeout_with_callback(&resolve).ok().map(drop),
            });
            if scheduled.is_none() {
                let _ = resolve.call0(&JsValue::NULL);
            }
        });
        let _ = wasm_bindgen_futures::JsFuture::from(next).await;
    }
}

/// Yields control back to the browser event loop for one macrotask turn so
/// long-running chunked calculations stay responsive and cancellable.
pub(crate) async fn yield_now() {
    let next = js_sys::Promise::new(&mut |resolve, _| {
        let scheduled = web_sys::window()
            .and_then(|window| window.set_timeout_with_callback(&resolve).ok())
            .map(drop);
        if scheduled.is_none() {
            let _ = resolve.call0(&JsValue::NULL);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(next).await;
}

pub(crate) fn start() {
    std::panic::set_hook(Box::new(|info| lifecycle::crash(&info.to_string())));
    ask_before_unload();
    lifecycle::watch_page_hide();
}

fn js(message: impl std::fmt::Display) -> JsError {
    JsError::new(&message.to_string())
}

/// Start the editor in `element`, which it fills, showing `data` read as
/// `format` when given. `on_missing_font` is called with "ja", "ko" or "zh",
/// once for each, the first time text in that language has characters no
/// loaded font draws. With `sync_title`, the page's title follows the
/// document's, as the desktop window's does. `name` titles the first drawing,
/// `data`'s or the empty one, as `load`'s does. Only one editor runs at a time.
/// A new mount waits for a destroyed editor's event loop to finish.
///
/// With `read_only`, the user can pan and zoom the drawing but not change it,
/// while the page still loads, saves and exports it. `theme` makes the
/// interface `light`, `dark` or as the `system` is until the user chooses one
/// in Settings; the user's own Appearance setting, which it leaves as it was,
/// applies without one.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)] // The JavaScript signature.
pub async fn mount(
    element: web_sys::Element,
    data: Option<Vec<u8>>,
    format: Option<String>,
    on_missing_font: Option<js_sys::Function>,
    sync_title: bool,
    name: Option<String>,
    read_only: Option<bool>,
    theme: Option<String>,
) -> Result<(), JsError> {
    let read_only = read_only.unwrap_or(false);
    if !matches!(theme.as_deref(), None | Some("light" | "dark" | "system")) {
        return Err(js("The theme must be light, dark or system"));
    }
    let _reservation = lifecycle::reserve().await?;
    // Read the drawing first, so data that cannot be read leaves the page free
    // to mount again.
    let opened = match data {
        Some(data) => {
            let cancel = reshiki::browser_worker::Cancel::default();
            Some(
                read_drawing(data, format.as_deref().unwrap_or("auto"), &cancel)
                    .await
                    .map_err(js)?,
            )
        }
        None => None,
    };
    // Decide on antialiasing before launch. It leaves some WebGL2 fallback
    // canvases blank, so only enable it when WebGPU is available.
    let antialiasing = webgpu().await;
    storage::open().await;
    lifecycle::check_failed()?;
    if !element.is_connected() {
        return Err(js("Mount the editor on an element attached to the page"));
    }
    // Hand winit the canvas itself. A document-level id lookup misses canvases
    // inside a shadow root and can match unrelated elements on the host page.
    let document = element
        .owner_document()
        .ok_or_else(|| js("The element has no page"))?;
    let canvas = document
        .create_element("canvas")
        .ok()
        .and_then(|node| node.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        .ok_or_else(|| js("Could not create the editor canvas"))?;
    element
        .append_child(&canvas)
        .map_err(|_| js("Could not add the editor canvas"))?;
    let canvas_element: web_sys::HtmlElement = canvas.clone().unchecked_into();
    let (sender, receiver) = mpsc::unbounded();
    let _ = match (opened, name) {
        (Some((doc, warnings)), name) => sender.unbounded_send(Request::Load {
            doc: Box::new(doc),
            warnings,
            name,
            ticket: None,
        }),
        (None, Some(name)) => sender.unbounded_send(Request::Name(name)),
        (None, None) => Ok(()),
    };
    let instance = HOST.with_borrow_mut(|host| {
        let instance = host.instance + 1;
        *host = Host {
            instance,
            requests: Some(sender),
            receiver: Some(receiver),
            // No asynchronous call from an earlier mount can claim this
            // editor's reply id or present a still-current load ticket.
            next_reply: host.next_reply,
            loads: host.loads + 1,
            on_missing_font,
            sync_title,
            canvas: Some(canvas_element.clone()),
            ..Host::default()
        };
        instance
    });
    // Before the ⌘ swap, so it sees the keys as pressed.
    if !read_only {
        let paste = canvas_paste(&element, canvas_element.clone());
        HOST.with_borrow_mut(|host| host.canvas_paste = paste);
    }
    if crate::platform::mac() {
        let swap = command_key(&element);
        HOST.with_borrow_mut(|host| host.command_key = swap);
    }
    let drops = file_drops(&element, read_only);
    let input_method = ime::start(&element, canvas_element.clone());
    let live_status = live_status(&element);
    let _ = canvas_element.style().set_property("touch-action", "none");
    let _ = canvas_element.set_attribute("role", "application");
    let label = if read_only {
        "ReShiki molecular drawing viewer"
    } else {
        "ReShiki molecular drawing editor"
    };
    let _ = canvas_element.set_attribute("aria-label", label);
    if let Some(status) = &live_status {
        let _ = canvas_element.set_attribute("aria-describedby", &status.id());
    }
    let system = (theme.as_deref() == Some("system"))
        .then(system_theme)
        .flatten();
    let host_dark = theme
        .map(|theme| theme == "dark" || system.as_ref().is_some_and(|(query, _)| query.matches()));
    HOST.with_borrow_mut(|host| {
        host.system_theme = system;
        host.drops = Some((element, drops));
        host.input_method = input_method;
        host.live_status = live_status;
    });
    lifecycle::attach(canvas, instance);
    if let Err(reason) = crate::run(
        crate::session::Arguments {
            read_only,
            host_dark,
            phone: phone(),
            ..Default::default()
        },
        Default::default(),
        antialiasing,
    ) {
        let _ = destroy();
        lifecycle::crash(&reason.to_string());
        return Err(js(reason));
    }
    Ok(())
}

/// Whether the device is a phone: its main pointer is a finger and one side of
/// its screen is short. The screen rather than the page is measured, so an
/// editor in a small frame on a tablet keeps the ordinary layout.
fn phone() -> bool {
    const PHONE: &str = "(pointer: coarse) and (max-device-width: 599px), \
                         (pointer: coarse) and (max-device-height: 599px)";
    web_sys::window()
        .and_then(|window| window.match_media(PHONE).ok()?)
        .is_some_and(|query| query.matches())
}

/// Whether the system is dark, with a listener that tells the editor when it
/// changes.
fn system_theme() -> Option<(web_sys::MediaQueryList, ThemeListener)> {
    let query = web_sys::window()?
        .match_media("(prefers-color-scheme: dark)")
        .ok()??;
    let changed = query.clone();
    let listener = ThemeListener::new(move || {
        let _ = send(Request::Theme(changed.matches()));
    });
    query
        .add_event_listener_with_callback("change", listener.as_ref().unchecked_ref())
        .ok()?;
    Some((query, listener))
}

/// Keep status text in the accessibility tree without taking canvas space.
fn live_status(element: &web_sys::Element) -> Option<web_sys::HtmlElement> {
    let status: web_sys::HtmlElement = element
        .owner_document()?
        .create_element("div")
        .ok()?
        .dyn_into()
        .ok()?;
    status.set_id("reshiki-editor-status");
    let _ = status.set_attribute("aria-live", "polite");
    let _ = status.set_attribute("aria-atomic", "true");
    // CSSOM also works with the host page's strict Content-Security-Policy.
    status.style().set_css_text(
        "position: absolute; width: 1px; height: 1px; padding: 0; margin: -1px; \
         overflow: hidden; clip-path: inset(50%); white-space: nowrap; border: 0; \
         pointer-events: none",
    );
    element.append_child(&status).ok()?;
    Some(status)
}

/// Ask before the page unloads with unsaved changes. The browser never sends
/// the window a close request, so the desktop's save dialog cannot run. The
/// listener lives as long as the page; after `destroy` nothing is dirty.
fn ask_before_unload() {
    let ask = Closure::<dyn FnMut(web_sys::Event)>::new(|event: web_sys::Event| {
        if HOST.with_borrow(|host| host.dirty) {
            // Browsers show their own "Leave site?" text.
            event.prevent_default();
            if let Some(event) = event.dyn_ref::<web_sys::BeforeUnloadEvent>() {
                event.set_return_value("");
            }
        }
    });
    if let Some(window) = web_sys::window() {
        let _ =
            window.add_event_listener_with_callback("beforeunload", ask.as_ref().unchecked_ref());
    }
    ask.forget();
}

/// The system the browser runs on, as `navigator.userAgentData.platform`
/// ("macOS", "Windows") or else `navigator.platform` ("MacIntel", "Win32")
/// names it.
pub(crate) fn platform_name() -> String {
    let Some(navigator) = web_sys::window().map(|window| window.navigator()) else {
        return String::new();
    };
    js_sys::Reflect::get(&navigator, &"userAgentData".into())
        .ok()
        .filter(|data| data.is_object())
        .and_then(|data| js_sys::Reflect::get(&data, &"platform".into()).ok())
        .and_then(|platform| platform.as_string())
        .filter(|platform| !platform.is_empty())
        .or_else(|| navigator.platform().ok())
        .unwrap_or_default()
}

/// `canvas_paste`'s listeners, one per event, as the paste listener's key
/// reaches the key listener while it runs.
type PasteListeners = [(&'static str, Closure<dyn FnMut(web_sys::Event)>); 2];

thread_local! {
    /// A Ctrl/⌘+V press held back until the page has the clipboard's text.
    static HELD_PASTE: RefCell<Option<web_sys::KeyboardEvent>> = const { RefCell::new(None) };
    /// While `relay_key` hands a held key to the editor.
    static RELAYING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Keep the canvas's Ctrl/⌘+V clipboard handoff. The native paste event
/// supplies clipboard text where available; otherwise a browser API read
/// precedes the drawing shortcut. Text widgets use the input-method textarea's
/// native paste event instead and never replay a key (see `ime`).
fn canvas_paste(
    element: &web_sys::Element,
    canvas: web_sys::HtmlElement,
) -> Option<PasteListeners> {
    let window = web_sys::window()?;
    let instance = HOST.with_borrow(|host| host.instance);
    let element = element.clone();
    let mac = crate::platform::mac();
    let paste = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        let Some(paste) = event.dyn_ref::<web_sys::ClipboardEvent>() else {
            return;
        };
        let Some(key) = HELD_PASTE.take() else {
            return;
        };
        // The canvas handles the drawing shortcut, not native text insertion.
        paste.prevent_default();
        let text = paste
            .clipboard_data()
            .and_then(|data| data.get_data("text/plain").ok())
            .filter(|text| !text.is_empty());
        if let Some(text) = &text {
            text_drawn(text);
        }
        window_clipboard::set_contents(text);
        relay_key(&key);
    });
    let keys = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        if RELAYING.get() {
            return;
        }
        let Some(key) = event.dyn_ref::<web_sys::KeyboardEvent>() else {
            return;
        };
        let command = if mac { key.meta_key() } else { key.ctrl_key() };
        // Shift+V is the drawing's flip, which must not read the clipboard.
        if !command
            || key.alt_key()
            || key.shift_key()
            || !is_v(key)
            || !editor_keys(&event, &element, &canvas)
        {
            return;
        }
        // A real editable target can receive the browser's native paste.
        // Replaying V after an asynchronous clipboard permission prompt can
        // reach Iced before its modifier update and type a literal "v".
        if event_target(&event)
            .is_some_and(|target| target.is_instance_of::<web_sys::HtmlTextAreaElement>())
        {
            return;
        }
        // winit would cancel the key, and with it the paste event.
        key.stop_immediate_propagation();
        HELD_PASTE.set(Some(key.clone()));
        // Browsers that send no paste event here get the key next turn,
        // with the text read through the Clipboard API where allowed.
        let fallback = Closure::once_into_js(move || {
            if !current_instance(instance) {
                return;
            }
            if let Some(key) = HELD_PASTE.take() {
                wasm_bindgen_futures::spawn_local(async move {
                    let text = read_clipboard_text().await;
                    if current_instance(instance) {
                        window_clipboard::set_contents(text);
                        relay_key(&key);
                    }
                });
            }
        });
        if let Some(window) = web_sys::window() {
            let _ = window.set_timeout_with_callback(fallback.unchecked_ref());
        }
    });
    let listeners = [("keydown", keys), ("paste", paste)];
    for (name, listener) in &listeners {
        // Capture runs before winit's listeners and the ⌘ swap.
        let _ = window.add_event_listener_with_callback_and_bool(
            name,
            listener.as_ref().unchecked_ref(),
            true,
        );
    }
    Some(listeners)
}

fn current_instance(instance: u64) -> bool {
    HOST.with_borrow(|host| host.instance == instance && host.requests.is_some())
}

/// Window listeners see the shadow host as the target. The first entry still
/// identifies the editor control that received the event.
fn event_target(event: &web_sys::Event) -> Option<web_sys::Element> {
    event.composed_path().get(0).dyn_into().ok()
}

/// Whether `event` is for the editor's own keys: its mounted canvas, or an
/// element of the editor marked `data-reshiki-keys`, and not a page control
/// placed inside the editor's element.
fn editor_keys(
    event: &web_sys::Event,
    element: &web_sys::Element,
    canvas: &web_sys::Element,
) -> bool {
    let Some(target) = event_target(event) else {
        return false;
    };
    &target == canvas
        || (target.has_attribute("data-reshiki-keys") && element.contains(Some(&target)))
}

/// Whether `key` is V, by the character it types on a Latin layout or else
/// where it sits, as iced reads shortcuts.
fn is_v(key: &web_sys::KeyboardEvent) -> bool {
    let typed = key.key();
    let mut chars = typed.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if c.is_ascii_alphabetic() => c.eq_ignore_ascii_case(&'v'),
        _ => key.code() == "KeyV",
    }
}

/// The clipboard's text through the Clipboard API, when the page may read it.
async fn read_clipboard_text() -> Option<String> {
    let clipboard = js_sys::Reflect::get(&web_sys::window()?.navigator(), &"clipboard".into())
        .ok()?
        .dyn_into::<web_sys::Clipboard>()
        .ok()?;
    wasm_bindgen_futures::JsFuture::from(clipboard.read_text())
        .await
        .ok()?
        .as_string()
        .filter(|text| !text.is_empty())
}

/// Hand a held key press to the editor's canvas as pressed.
fn relay_key(key: &web_sys::KeyboardEvent) {
    let Some(canvas) = HOST.with_borrow(|host| host.canvas.clone()) else {
        return;
    };
    let canvas_el: &web_sys::Element = &canvas;
    // The read may have waited for browser permission. Do not deliver its
    // drawing shortcut to a text widget or another page control focused since.
    let focus = ime::active_element();
    if focus.as_ref() != Some(canvas_el) {
        return;
    }
    let init = web_sys::KeyboardEventInit::new();
    init.set_bubbles(true);
    init.set_composed(true);
    init.set_cancelable(true);
    init.set_key(&key.key());
    init.set_code(&key.code());
    init.set_location(key.location());
    init.set_repeat(key.repeat());
    init.set_ctrl_key(key.ctrl_key());
    init.set_meta_key(key.meta_key());
    init.set_shift_key(key.shift_key());
    init.set_alt_key(key.alt_key());
    let Ok(relayed) = web_sys::KeyboardEvent::new_with_keyboard_event_init_dict("keydown", &init)
    else {
        return;
    };
    RELAYING.set(true);
    let _ = canvas.dispatch_event(&relayed);
    RELAYING.set(false);
}

/// The events whose ⌘ and Control `command_key` trades.
const SWAPPED_EVENTS: [&str; 15] = [
    "keydown",
    "keyup",
    "pointerdown",
    "pointermove",
    "pointerup",
    "pointercancel",
    "pointerover",
    "pointerout",
    "wheel",
    "mousedown",
    "mousemove",
    "mouseup",
    "click",
    "dblclick",
    "contextmenu",
];

/// Make ⌘ the Command key on a Mac, as in the desktop app. iced decides at
/// build time that Command is Control everywhere but macOS, and a browser
/// build is never macOS, so the editor's key and pointer events trade ⌘ and
/// Control before winit reads them (see platform.rs). Control-click is the
/// Mac's secondary click, so it reaches the editor as a right-click.
fn command_key(element: &web_sys::Element) -> Option<Closure<dyn FnMut(web_sys::Event)>> {
    use std::cell::Cell;
    let window = web_sys::window()?;
    let element = element.clone();
    // The pointer whose Control-click became a right-click, until it lifts.
    let secondary: Cell<Option<JsValue>> = Cell::new(None);
    let swap = Closure::<dyn FnMut(web_sys::Event)>::new(move |event: web_sys::Event| {
        let inside = event_target(&event).is_some_and(|target| element.contains(Some(&target)));
        let get = |name: &str| js_sys::Reflect::get(&event, &name.into()).ok();
        let flag = |name: &str| get(name).and_then(|value| value.as_bool());
        let (true, Some(control), Some(command)) = (inside, flag("ctrlKey"), flag("metaKey"))
        else {
            return;
        };
        let set = |name: &str, value: JsValue| {
            let descriptor = js_sys::Object::new();
            let _ = js_sys::Reflect::set(&descriptor, &"value".into(), &value);
            js_sys::Object::define_property(&event, &name.into(), &descriptor);
        };
        let kind = event.type_();
        if kind.starts_with("pointer") {
            let pointer = get("pointerId").unwrap_or(JsValue::NULL);
            let button = get("button").and_then(|value| value.as_f64());
            let buttons = get("buttons")
                .and_then(|value| value.as_f64())
                .unwrap_or(0.) as u32;
            let mouse = get("pointerType").and_then(|value| value.as_string());
            let held = secondary.take();
            let ours = held.as_ref() == Some(&pointer);
            if kind == "pointerdown"
                && control
                && button == Some(0.)
                && mouse.as_deref() == Some("mouse")
            {
                set("button", 2.into());
                set("buttons", ((buttons & !1) | 2).into());
                secondary.set(Some(pointer));
            } else if ours {
                if button == Some(0.) {
                    set("button", 2.into());
                }
                if buttons & 1 != 0 {
                    set("buttons", ((buttons & !1) | 2).into());
                }
                if !matches!(kind.as_str(), "pointerup" | "pointercancel") {
                    secondary.set(held);
                }
            } else {
                secondary.set(held);
            }
        }
        set("ctrlKey", command.into());
        set("metaKey", control.into());
    });
    for name in SWAPPED_EVENTS {
        // Capture runs before winit's listeners on the canvas.
        let _ = window.add_event_listener_with_callback_and_bool(
            name,
            swap.as_ref().unchecked_ref(),
            true,
        );
    }
    Some(swap)
}

/// The drag events `file_drops` handles.
const DRAG_EVENTS: [&str; 4] = ["dragenter", "dragover", "dragleave", "drop"];

/// Take files dropped on `element` into the editor, which opens or inserts
/// them as the desktop app does. The browser would otherwise show or
/// download the file in place of the page. A read-only editor refuses them.
fn file_drops(element: &web_sys::Element, read_only: bool) -> DragListener {
    use std::cell::Cell;
    // dragenter and dragleave also fire on moving between the element's
    // children; the files leave when the count is back at zero.
    let inside = Cell::new(0u32);
    let drops = DragListener::new(move |event: web_sys::DragEvent| {
        let Some(transfer) = event.data_transfer() else {
            return;
        };
        if !transfer.types().includes(&"Files".into(), 0) {
            return;
        }
        event.prevent_default();
        if read_only {
            transfer.set_drop_effect("none");
            return;
        }
        match event.type_().as_str() {
            "dragenter" => {
                if inside.get() == 0 {
                    let files = transfer.items().length() as usize;
                    let _ = send(Request::Drag(files.max(1)));
                }
                inside.set(inside.get() + 1);
            }
            "dragover" => transfer.set_drop_effect("copy"),
            "dragleave" => {
                inside.set(inside.get().saturating_sub(1));
                if inside.get() == 0 {
                    let _ = send(Request::Drag(0));
                }
            }
            "drop" => {
                inside.set(0);
                let _ = send(Request::Drag(0));
                let files = transfer
                    .files()
                    .map(|list| files(&list))
                    .unwrap_or_default();
                let _ = send(Request::Drop(files));
            }
            _ => {}
        }
    });
    for name in DRAG_EVENTS {
        let _ = element.add_event_listener_with_callback(name, drops.as_ref().unchecked_ref());
    }
    drops
}

fn files(list: &web_sys::FileList) -> Vec<web_sys::File> {
    (0..list.length()).filter_map(|i| list.get(i)).collect()
}

/// A dropped batch may include unreadable files. Give the user a receipt for
/// them while still inserting the files we could read.
pub(crate) async fn read_files(
    files: Vec<web_sys::File>,
    limit: fn(&Path) -> u64,
) -> Result<(Vec<crate::app::Picked>, Vec<String>), String> {
    let mut skipped = Vec::new();
    let files = files.into_iter().map(|file| (file, None)).collect();
    let read = read_picked(files, limit, Some(&mut skipped)).await?;
    Ok((read, skipped))
}

/// Read up to one byte beyond the format limit so the loader can report oversize files.
async fn read_file(file: web_sys::File, limit: fn(&Path) -> u64) -> Result<Vec<u8>, String> {
    let name = file.name();
    let failed = || format!("Could not read {name}");
    let size = file.size() as u64;
    let length = crate::app::read_length(size, limit(Path::new(&name)));
    let blob: web_sys::Blob = if length < size {
        file.slice_with_f64_and_f64(0., length as f64)
            .map_err(|_| failed())?
    } else {
        file.into()
    };
    let buffer = wasm_bindgen_futures::JsFuture::from(blob.array_buffer())
        .await
        .map_err(|_| failed())?;
    Ok(js_sys::Uint8Array::new(&buffer).to_vec())
}

/// Files the user chooses with the browser's file chooser, by name with their
/// contents and handles. Import may collect failed reads in `skipped`.
/// `extensions`, without dots, limit the choice when given. The File
/// System Access picker is used where available, otherwise a hidden file input.
pub(crate) async fn pick(
    extensions: &[&str],
    multiple: bool,
    limit: fn(&Path) -> u64,
    skipped: Option<&mut Vec<String>>,
) -> Result<Vec<crate::app::Picked>, String> {
    let Some(window) = web_sys::window() else {
        return Ok(vec![]);
    };
    let files = match open_file_picker(&window, extensions, multiple).await {
        Some(files) => files?,
        None => file_input(&window, extensions, multiple)
            .await
            .into_iter()
            .map(|file| (file, None))
            .collect(),
    };
    read_picked(files, limit, skipped).await
}

async fn read_picked(
    files: Vec<(web_sys::File, Option<JsValue>)>,
    limit: fn(&Path) -> u64,
    mut skipped: Option<&mut Vec<String>>,
) -> Result<Vec<crate::app::Picked>, String> {
    let mut picked = Vec::with_capacity(files.len());
    let mut unread = Vec::new();
    for (file, handle) in files {
        let path = file.name().into();
        match read_file(file, limit).await {
            Ok(contents) => picked.push(crate::app::Picked {
                path,
                contents,
                handle,
            }),
            Err(error) => match &mut skipped {
                Some(skipped) => {
                    unread.push(path);
                    skipped.push(error);
                }
                None => return Err(error),
            },
        }
    }
    if let Some(skipped) = skipped {
        crate::app::check_unread_companions(&mut picked, &unread, skipped);
    }
    Ok(picked)
}

/// `showOpenFilePicker`, or None when the page cannot use it, as in Firefox,
/// Safari and cross-origin frames.
async fn open_file_picker(
    window: &web_sys::Window,
    extensions: &[&str],
    multiple: bool,
) -> Option<Result<Vec<(web_sys::File, Option<JsValue>)>, String>> {
    use js_sys::{Array, Function, Object, Promise, Reflect};
    use wasm_bindgen_futures::JsFuture;
    let picker = Reflect::get(window, &"showOpenFilePicker".into())
        .ok()?
        .dyn_into::<Function>()
        .ok()?;
    let options = Object::new();
    let _ = Reflect::set(&options, &"multiple".into(), &multiple.into());
    // The picker refuses extensions longer than 16 characters or with other
    // characters than letters, digits, + and .; the choice is then unfiltered.
    let valid = |extension: &&str| {
        extension.len() < 16
            && extension
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.'))
    };
    if !extensions.is_empty() && extensions.iter().all(valid) {
        let accept = Object::new();
        let suffixes: Array = extensions
            .iter()
            .map(|extension| JsValue::from(format!(".{extension}")))
            .collect();
        let _ = Reflect::set(&accept, &"application/octet-stream".into(), &suffixes);
        let kind = Object::new();
        let _ = Reflect::set(&kind, &"accept".into(), &accept);
        let _ = Reflect::set(&options, &"types".into(), &Array::of1(&kind));
    }
    let picked = picker
        .call1(window, &options)
        .ok()?
        .dyn_into::<Promise>()
        .ok()?;
    let handles = match JsFuture::from(picked).await {
        Ok(handles) => Array::from(&handles),
        // Dismissing the picker rejects with an AbortError; other errors
        // leave the choice to the file input.
        Err(thrown) => {
            let name = Reflect::get(&thrown, &"name".into()).ok()?.as_string();
            return (name.as_deref() == Some("AbortError")).then(|| Ok(Vec::new()));
        }
    };
    let mut files = vec![];
    for handle in handles.iter() {
        let name = Reflect::get(&handle, &"name".into())
            .ok()
            .and_then(|name| name.as_string())
            .unwrap_or_default();
        let file = Reflect::get(&handle, &"getFile".into())
            .ok()
            .and_then(|get| get.dyn_into::<Function>().ok())
            .and_then(|get| get.call0(&handle).ok())
            .and_then(|file| file.dyn_into::<Promise>().ok());
        let file = match file {
            Some(file) => JsFuture::from(file)
                .await
                .ok()
                .and_then(|file| file.dyn_into::<web_sys::File>().ok()),
            None => None,
        };
        match file {
            Some(file) => files.push((file, Some(handle))),
            None => return Some(Err(format!("Could not read {name}"))),
        }
    }
    Some(Ok(files))
}

pub(crate) fn can_save_file() -> bool {
    web_sys::window().is_some_and(|window| {
        // Chromium exposes the method in cross-origin frames but forbids
        // opening its picker there. Embedded editors use downloads instead.
        let same_origin = window.top().ok().flatten().is_some_and(|top| {
            js_sys::Reflect::get(&top, &"origin".into()).ok() == Some(window.origin().into())
        });
        same_origin
            && js_sys::Reflect::get(&window, &"showSaveFilePicker".into())
                .is_ok_and(|picker| picker.is_function())
    })
}

/// Choose the destination before serializing the drawing, while the browser
/// still has the Save command's user activation. Cancellation keeps the tab.
pub(crate) async fn save_file_picker(
    name: &str,
    description: &str,
    suffixes: &[&str],
) -> Result<Option<JsValue>, String> {
    use js_sys::{Array, Function, Object, Promise, Reflect};
    let window = web_sys::window().ok_or("The page has no window")?;
    let options = Object::new();
    let _ = Reflect::set(&options, &"suggestedName".into(), &name.into());
    let _ = Reflect::set(&options, &"excludeAcceptAllOption".into(), &JsValue::TRUE);
    let accept = Object::new();
    let extensions: Array = suffixes
        .iter()
        .map(|extension| JsValue::from(format!(".{extension}")))
        .collect();
    let _ = Reflect::set(&accept, &"application/octet-stream".into(), &extensions);
    let kind = Object::new();
    let _ = Reflect::set(&kind, &"description".into(), &description.into());
    let _ = Reflect::set(&kind, &"accept".into(), &accept);
    let _ = Reflect::set(&options, &"types".into(), &Array::of1(&kind));
    let result = async {
        let picker = Reflect::get(&window, &"showSaveFilePicker".into())?.dyn_into::<Function>()?;
        let promise = picker.call1(&window, &options)?.dyn_into::<Promise>()?;
        wasm_bindgen_futures::JsFuture::from(promise).await
    }
    .await;
    match result {
        Ok(handle) => Ok(Some(handle)),
        Err(error) if js_error_name(&error).as_deref() == Some("AbortError") => Ok(None),
        Err(error) => Err(format!("Could not choose a save file: {error:?}")),
    }
}

fn js_error_name(error: &JsValue) -> Option<String> {
    js_sys::Reflect::get(error, &"name".into())
        .ok()?
        .as_string()
}

/// Ask for write access while the Save command still has user activation.
pub(crate) async fn request_write_permission(handle: &JsValue) -> Result<(), String> {
    let handle: &FileHandle = handle.unchecked_ref();
    let options = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&options, &"mode".into(), &"readwrite".into());
    let request = async {
        if handle
            .query_permission(&options)
            .await?
            .as_string()
            .as_deref()
            != Some("granted")
            && handle
                .request_permission(&options)
                .await?
                .as_string()
                .as_deref()
                != Some("granted")
        {
            return Err(JsValue::from_str("Write permission was not granted"));
        }
        Ok(())
    };
    request
        .await
        .map_err(|error: JsValue| format!("Could not save the file: {error:?}"))
}

/// Complete a save only after the writable stream closes successfully.
/// Call [`request_write_permission`] first, while user activation is active.
pub(crate) async fn write_file(handle: &JsValue, bytes: &[u8]) -> Result<(), String> {
    let handle: &FileHandle = handle.unchecked_ref();
    let write = async {
        let writable = handle.create_writable().await?;
        let result = async {
            writable.write(&js_sys::Uint8Array::from(bytes)).await?;
            writable.close().await?;
            Ok(())
        }
        .await;
        if result.is_err() {
            let _ = writable.abort().await;
        }
        result
    };
    write
        .await
        .map_err(|error: JsValue| format!("Could not save the file: {error:?}"))
}

/// Bare browser file names cannot establish identity; only handles can.
pub(crate) async fn same_entry(handle: &JsValue, other: &JsValue) -> Result<bool, String> {
    handle
        .unchecked_ref::<FileHandle>()
        .is_same_entry(other)
        .await
        .ok()
        .and_then(|same| same.as_bool())
        .ok_or_else(|| "Could not verify whether this file is already open".into())
}

/// A hidden `<input type=file>`, answered by its change or cancel event.
async fn file_input(
    window: &web_sys::Window,
    extensions: &[&str],
    multiple: bool,
) -> Vec<web_sys::File> {
    let Some((document, body)) = window
        .document()
        .and_then(|document| Some((document.clone(), document.body()?)))
    else {
        return vec![];
    };
    let Some(input) = document
        .create_element("input")
        .ok()
        .and_then(|input| input.dyn_into::<web_sys::HtmlInputElement>().ok())
    else {
        return vec![];
    };
    input.set_type("file");
    input.set_multiple(multiple);
    input.set_hidden(true);
    if !extensions.is_empty() {
        let accept: Vec<_> = extensions.iter().map(|e| format!(".{e}")).collect();
        input.set_accept(&accept.join(","));
    }
    if body.append_child(&input).is_err() {
        return vec![];
    }
    let (sender, receiver) = oneshot::channel::<()>();
    let sender = std::rc::Rc::new(RefCell::new(Some(sender)));
    let answered = Closure::<dyn FnMut()>::new(move || {
        if let Some(sender) = sender.borrow_mut().take() {
            let _ = sender.send(());
        }
    });
    for name in ["change", "cancel"] {
        let _ = input.add_event_listener_with_callback(name, answered.as_ref().unchecked_ref());
    }
    input.click();
    let _ = receiver.await;
    let chosen = input.files().map(|list| files(&list)).unwrap_or_default();
    input.remove();
    drop(answered);
    chosen
}

/// Whether the browser offers a WebGPU adapter, which wgpu prefers to WebGL2.
async fn webgpu() -> bool {
    let Some(gpu) = web_sys::window()
        .and_then(|window| js_sys::Reflect::get(&window.navigator(), &"gpu".into()).ok())
        .filter(|gpu| gpu.is_object())
    else {
        return false;
    };
    let Some(adapter) = js_sys::Reflect::get(&gpu, &"requestAdapter".into())
        .ok()
        .and_then(|request| request.dyn_into::<js_sys::Function>().ok())
        .and_then(|request| request.call0(&gpu).ok())
        .and_then(|promise| promise.dyn_into::<js_sys::Promise>().ok())
    else {
        return false;
    };
    wasm_bindgen_futures::JsFuture::from(adapter)
        .await
        .is_ok_and(|adapter| adapter.is_object())
}

fn send(request: Request) -> Result<(), JsError> {
    HOST.with_borrow(|host| {
        host.requests
            .as_ref()
            .and_then(|requests| requests.unbounded_send(request).ok())
            .ok_or_else(|| js("The editor is not running"))
    })
}

/// Ask the app for something and wait for its answer.
async fn ask(request: impl FnOnce(u64) -> Request) -> Result<Reply, JsError> {
    let (sender, receiver) = oneshot::channel();
    let id = HOST.with_borrow_mut(|host| {
        host.next_reply += 1;
        host.replies.insert(host.next_reply, sender);
        host.next_reply
    });
    if let Err(stopped) = send(request(id)) {
        HOST.with_borrow_mut(|host| host.replies.remove(&id));
        return Err(stopped);
    }
    receiver
        .await
        .map_err(|_| js("The editor stopped"))?
        .map_err(js)
}

/// The tab in front as of the last update, by host ID, for calls that name
/// no tab.
fn front_tab() -> Option<String> {
    HOST.with_borrow(|host| host.front.as_ref().map(|front| front.tab().to_string()))
}

/// Replace the drawing in front with `data` read as `format`: `rsk`, `mol`,
/// `smiles`, `smarts`, `inchi`, `cdxml`, `cdx`, `rxn`, `rsmi` or `auto`, titled `name`
/// when given. With `document`, a tab ID exactly as `documents` lists it, only
/// if that tab is in front. Resolves once the drawing is in the editor, which
/// reports it to `onChange` as the host's; refuses if, before then, a newer
/// load was asked for, another tab came to the front, the drawing or its text
/// draft changed, or the tab closed. With `protect_unsaved`, also refuses to
/// replace a drawing with unsaved changes, a text draft, an edit not yet
/// applied, such as an equipment definition, or a pending insertion, paste
/// or drawing import. The check runs just before replacing the drawing.
#[wasm_bindgen]
pub async fn load(
    data: Vec<u8>,
    format: String,
    document: Option<String>,
    name: Option<String>,
    signal: Option<web_sys::AbortSignal>,
    protect_unsaved: Option<bool>,
) -> Result<LoadResult, JsError> {
    let aborted = || signal.as_ref().is_some_and(web_sys::AbortSignal::aborted);
    if aborted() {
        return Err(js("The load was canceled"));
    }
    let (instance, load, cancel, previous) = HOST.with_borrow_mut(|host| {
        if host.requests.is_none() {
            return Err(js("The editor is not running"));
        }
        host.loads += 1;
        let load = host.loads;
        let cancel = reshiki::browser_worker::Cancel::default();
        let previous = host.load_cancel.replace((load, cancel.clone()));
        Ok((host.instance, load, cancel, previous))
    })?;
    if let Some((_, previous)) = previous {
        previous.stop();
    }
    let _pending = PendingLoad(load);
    let _abort = signal
        .as_ref()
        .map(|signal| AbortGuard::attach(signal, instance, load));
    // Before the editor first updates, the app says what is in front, after
    // the drawing `mount` opened.
    let front = match HOST.with_borrow(|host| host.front.clone()) {
        Some(front) => front,
        None => match ask(Request::Front).await? {
            Reply::Front(front) => front,
            _ => return Err(js("The editor answered with something else")),
        },
    };
    if !current_instance(instance) {
        return Err(js("The editor stopped"));
    }
    if aborted() {
        return Err(js("The load was canceled"));
    }
    if !latest_load(load) {
        return Err(js("A newer load replaced this one"));
    }
    if document.is_some_and(|tab| tab != front.tab().to_string()) {
        return Err(js(
            "Only the tab in front can be loaded; name it by the ID documents() lists",
        ));
    }
    let parsed = read_drawing(data, &format, &cancel).await;
    drop(_pending);
    if !current_instance(instance) {
        return Err(js("The editor stopped"));
    }
    if aborted() {
        return Err(js("The load was canceled"));
    }
    if !latest_load(load) {
        return Err(js("A newer load replaced this one"));
    }
    let (doc, warnings) = parsed.map_err(js)?;
    let applied = ask(|reply| Request::Load {
        doc: Box::new(doc),
        warnings: warnings.clone(),
        name,
        ticket: Some(LoadTicket {
            reply,
            load,
            front,
            protect_unsaved: protect_unsaved.unwrap_or(false),
        }),
    })
    .await;
    if let Err(error) = applied {
        return Err(if aborted() {
            js("The load was canceled")
        } else {
            error
        });
    }
    Ok(LoadResult { warnings })
}

async fn read_drawing(
    data: Vec<u8>,
    format: &str,
    cancel: &reshiki::browser_worker::Cancel,
) -> Result<(Document, Vec<String>), String> {
    if matches!(format, "rsk" | "reshiki") {
        let (doc, _) = reshiki::browser_render::native::read(data, cancel).await?;
        return Ok((doc, Vec::new()));
    }
    formats::read_with_warnings(data, format, &LocalEngine::for_load(cancel)).await
}

struct PendingLoad(u64);
impl Drop for PendingLoad {
    fn drop(&mut self) {
        let cancel = HOST.with_borrow_mut(|host| {
            if host
                .load_cancel
                .as_ref()
                .is_some_and(|(load, _)| *load == self.0)
            {
                host.load_cancel.take().map(|(_, cancel)| cancel)
            } else {
                None
            }
        });
        if let Some(cancel) = cancel {
            cancel.stop();
        }
    }
}

/// Invalidate a specific `load` id and stop its worker parse synchronously
/// when its `AbortSignal` aborts, detaching the listener once `load` settles.
struct AbortGuard {
    signal: web_sys::AbortSignal,
    listener: Closure<dyn FnMut()>,
}

impl AbortGuard {
    fn attach(signal: &web_sys::AbortSignal, instance: u64, load: u64) -> Self {
        let listener = Closure::<dyn FnMut()>::new(move || {
            let cancel = HOST.with_borrow_mut(|host| {
                if host.instance != instance {
                    return None;
                }
                // Invalidating only this load id stops a queued Request::Load
                // from committing without disturbing any newer host load.
                if host.loads == load {
                    host.loads += 1;
                }
                if host.load_cancel.as_ref().is_some_and(|(id, _)| *id == load) {
                    host.load_cancel.take().map(|(_, cancel)| cancel)
                } else {
                    None
                }
            });
            if let Some(cancel) = cancel {
                cancel.stop();
            }
        });
        let _ = signal.add_event_listener_with_callback("abort", listener.as_ref().unchecked_ref());
        Self {
            signal: signal.clone(),
            listener,
        }
    }
}

impl Drop for AbortGuard {
    fn drop(&mut self) {
        let _ = self
            .signal
            .remove_event_listener_with_callback("abort", self.listener.as_ref().unchecked_ref());
    }
}

/// Whether `load` is the page's latest call to `load`.
pub(crate) fn latest_load(load: u64) -> bool {
    HOST.with_borrow(|host| host.loads == load)
}

/// Warnings also displayed in the editor's status line after a load.
#[wasm_bindgen(getter_with_clone)]
pub struct LoadResult {
    pub warnings: Vec<String>,
}

/// A drawing as `format`: `rsk`, `mol`, `smiles`, `smarts`, `inchi`, `cdxml`, `cdx`,
/// `rxn`, `rsmi`, or a figure (`svg`, `png` or `pdf`) as Export makes it. With
/// `document`, a tab ID exactly as `documents` lists it, that tab even if it
/// is behind; otherwise the tab in front when called. Refuses if that tab has
/// closed.
#[wasm_bindgen]
pub async fn save(format: String, document: Option<String>) -> Result<Vec<u8>, JsError> {
    let instance = HOST.with_borrow(|host| host.instance);
    let tab = document.or_else(front_tab);
    let Reply::Doc(doc) = ask(|id| Request::Snapshot(id, tab)).await? else {
        return Err(js("The editor answered with something else"));
    };
    if !current_instance(instance) {
        return Err(js("The editor stopped"));
    }
    let cancel = reshiki::browser_worker::Cancel::default();
    let id = HOST.with_borrow_mut(|host| {
        host.next_reply += 1;
        host.exports.insert(host.next_reply, cancel.clone());
        host.next_reply
    });
    let _pending = PendingExport(id);
    let output = reshiki::browser_render::save(*doc, &format, &cancel).await;
    if !current_instance(instance) {
        return Err(js("The editor stopped"));
    }
    output.map_err(js)
}

/// The open tabs in strip order, as a JSON array of
/// `{id, title, active, dirty, revision}`; `id` names the tab to `load`,
/// `save` and `markSaved`. `revision` is opaque: it changes when the drawing
/// is replaced or edited, or its text draft is begun or typed in.
#[wasm_bindgen]
pub async fn documents() -> Result<String, JsError> {
    match ask(Request::Documents).await? {
        Reply::Documents(list) => Ok(list),
        _ => Err(js("The editor answered with something else")),
    }
}

/// The page saved the tab `document`, or else the one in front when called,
/// at `revision` from `documents`, `onChange` or `onSave`, or as it stands:
/// it no longer has unsaved changes. Refuses if the tab closed or its
/// revision has changed, leaving it unsaved. A text draft still being typed
/// stays unsaved until it is applied.
#[wasm_bindgen(js_name = markSaved)]
pub async fn mark_saved(document: Option<String>, revision: Option<String>) -> Result<(), JsError> {
    let tab = document.or_else(front_tab);
    ask(|reply| Request::MarkSaved {
        reply,
        tab,
        revision,
    })
    .await?;
    Ok(())
}

/// The version of the page controls, so that a page can tell an older cached
/// editor, which has no such function and would ignore them: 1 has `mount`'s
/// `read_only` and `theme`, `load`'s `protect_unsaved`, `undo` and `redo`.
#[wasm_bindgen(js_name = hostControlsVersion)]
pub fn host_controls_version() -> u32 {
    1
}

/// Undo the last edit in the tab in front, as the editor's Undo does, and
/// report it to `onChange` as the user's. Does nothing with none to undo;
/// refuses in a read-only editor.
#[wasm_bindgen]
pub async fn undo() -> Result<(), JsError> {
    ask(|reply| Request::Step { reply, redo: false }).await?;
    Ok(())
}

/// Redo the edit last undone in the tab in front; see `undo`.
#[wasm_bindgen]
pub async fn redo() -> Result<(), JsError> {
    ask(|reply| Request::Step { reply, redo: true }).await?;
    Ok(())
}

/// Hand in-app Save and Save As to the page, or give them back to downloads
/// and the browser's file chooser with none. `callback(format, bytes,
/// {saveAs, name, document, revision})` gets the drawing as `format` (`rsk`)
/// and returns a promise of `true` once the page has kept it, or `false` when
/// the user cancelled; a rejection is shown as the save's failure. Only a
/// `true` marks that revision saved; edits made meanwhile stay unsaved.
/// `saveAs` is true when the user chose Save As, false for Save, even on a
/// drawing with no name yet.
#[wasm_bindgen(js_name = onSave)]
pub fn on_save(callback: Option<js_sys::Function>) {
    HOST.with_borrow_mut(|host| host.on_save = callback);
}

/// Hand in-app Open to the page, or give it back to the browser's file
/// chooser with none. `callback()` returns a promise of `null` when the user
/// cancelled, or `{data, format, name?}`, which opens in a new tab as a chosen
/// file named `name` would; `format` is as for `load`.
#[wasm_bindgen(js_name = onOpen)]
pub fn on_open(callback: Option<js_sys::Function>) {
    HOST.with_borrow_mut(|host| host.on_open = callback);
}

pub(crate) fn save_hook() -> Option<js_sys::Function> {
    HOST.with_borrow(|host| host.on_save.clone())
}

pub(crate) fn open_hook() -> Option<js_sys::Function> {
    HOST.with_borrow(|host| host.on_open.clone())
}

/// What the page's `onSave` callback is told besides the bytes.
pub(crate) struct SaveDetails {
    pub(crate) save_as: bool,
    pub(crate) name: String,
    pub(crate) document: String,
    pub(crate) revision: String,
}

/// A thrown value's message, for the status line.
fn thrown(value: &JsValue) -> String {
    value
        .dyn_ref::<js_sys::Error>()
        .map(|error| String::from(error.message()))
        .or_else(|| value.as_string())
        .unwrap_or_else(|| format!("{value:?}"))
}

/// Call `callback` and wait for what it, or the promise it returns, gives.
async fn settle(callback: &js_sys::Function, args: &js_sys::Array) -> Result<JsValue, String> {
    let answer = callback
        .apply(&JsValue::NULL, args)
        .map_err(|e| thrown(&e))?;
    wasm_bindgen_futures::JsFuture::from(js_sys::Promise::resolve(&answer))
        .await
        .map_err(|e| thrown(&e))
}

/// Hand `bytes` to the page's `onSave`: whether it kept them, or why not.
pub(crate) async fn host_save(
    callback: &js_sys::Function,
    bytes: &[u8],
    details: SaveDetails,
) -> Result<bool, String> {
    let object = js_sys::Object::new();
    for (key, value) in [
        ("saveAs", JsValue::from(details.save_as)),
        ("name", details.name.into()),
        ("document", details.document.into()),
        ("revision", details.revision.into()),
    ] {
        let _ = js_sys::Reflect::set(&object, &key.into(), &value);
    }
    let args = js_sys::Array::of3(&"rsk".into(), &js_sys::Uint8Array::from(bytes), &object);
    let answer = settle(callback, &args)
        .await
        .map_err(|reason| format!("Could not save the drawing: {reason}"))?;
    answer.as_bool().ok_or_else(|| {
        "Could not save the drawing: the page answered neither true nor false".into()
    })
}

/// Ask the page's `onOpen` for a drawing: its bytes, format and name, or
/// none when the user cancelled.
pub(crate) async fn host_open(
    callback: js_sys::Function,
) -> Result<Option<(Vec<u8>, String, Option<String>)>, String> {
    const FAILED: &str = "Could not open the drawing";
    let answer = settle(&callback, &js_sys::Array::new())
        .await
        .map_err(|reason| format!("{FAILED}: {reason}"))?;
    if answer.is_null() || answer.is_undefined() {
        return Ok(None);
    }
    let get = |key: &str| js_sys::Reflect::get(&answer, &key.into()).ok();
    let data = get("data")
        .and_then(|data| data.dyn_into::<js_sys::Uint8Array>().ok())
        .ok_or_else(|| format!("{FAILED}: the page gave no data bytes"))?;
    let format = get("format")
        .and_then(|format| format.as_string())
        .ok_or_else(|| format!("{FAILED}: the page gave no format"))?;
    let name = get("name").and_then(|name| name.as_string());
    Ok(Some((data.to_vec(), format, name)))
}

/// Call `callback` with the ID of the tab that comes to the front, or stop
/// with none.
#[wasm_bindgen(js_name = onTabChange)]
pub fn on_tab_change(callback: Option<js_sys::Function>) {
    HOST.with_borrow_mut(|host| host.on_tab_change = callback);
}

struct PendingExport(u64);
impl Drop for PendingExport {
    fn drop(&mut self) {
        if let Some(cancel) = HOST.with_borrow_mut(|host| host.exports.remove(&self.0)) {
            cancel.stop();
        }
    }
}

/// Call `callback` with `{source, revision, document}` whenever the drawing
/// in front or its revision changes: an edit, a text draft typed, another tab
/// coming to the front, or a load. `source` is `"host"` for the page's own
/// `load` and `"user"` otherwise; `document` is the front tab's ID. Stop with
/// none.
#[wasm_bindgen(js_name = onChange)]
pub fn on_change(callback: Option<js_sys::Function>) {
    HOST.with_borrow_mut(|host| host.on_change = callback);
}

/// Whether any tab has unsaved changes.
#[wasm_bindgen(js_name = isDirty)]
pub fn is_dirty() -> bool {
    HOST.with_borrow(|host| host.dirty)
}

/// Call `callback` with `true` when a tab gains unsaved changes and `false`
/// when none has any left, or stop with none.
#[wasm_bindgen(js_name = onDirtyChange)]
pub fn on_dirty_change(callback: Option<js_sys::Function>) {
    HOST.with_borrow_mut(|host| host.on_dirty_change = callback);
}

/// Call `callback` with the title, `Name • — ReShiki` while it has unsaved
/// changes, whenever it changes, or stop with none.
#[wasm_bindgen(js_name = onTitleChange)]
pub fn on_title_change(callback: Option<js_sys::Function>) {
    HOST.with_borrow_mut(|host| host.on_title_change = callback);
}

/// Run naming and export jobs in workers that `factory` returns: a new
/// module `Worker` running `worker.js` each time, made on first use.
#[wasm_bindgen(js_name = setWorker)]
pub fn set_worker(factory: js_sys::Function, render: Option<bool>) {
    reshiki::naming::set_worker(factory);
    reshiki::browser_render::set_enabled(render.unwrap_or(true));
}

fn call(callback: &js_sys::Function, argument: &JsValue, name: &str) {
    if let Err(thrown) = callback.call1(&JsValue::NULL, argument) {
        error(&format!("The {name} callback failed: {thrown:?}"));
    }
}

/// Add a TrueType or OpenType font (or collection) for drawing, measuring and
/// export, before or after `mount`. Text whose own font lacks a glyph falls
/// back to it. The font is kept in browser storage and added again on a later
/// visit once drawn text lacks a glyph; adding the same font again changes
/// nothing. Returns how many faces it holds.
#[wasm_bindgen(js_name = addFont)]
pub fn add_font(bytes: Vec<u8>) -> Result<usize, JsError> {
    let faces = storage::add_font(bytes).map_err(js)?;
    // Before mount the first frame has it anyway.
    let _ = send(Request::Redraw);
    Ok(faces)
}

/// The language whose font draws `c`, for the Chinese, Japanese and Korean
/// scripts; ideographs go to Japanese first.
fn cjk_language(c: char) -> Option<&'static str> {
    match c {
        '\u{1100}'..='\u{11FF}' // Hangul jamo
        | '\u{3130}'..='\u{318F}' // Hangul compatibility jamo
        | '\u{A960}'..='\u{A97F}' // Hangul jamo extended A
        | '\u{AC00}'..='\u{D7FF}' => Some("ko"), // Hangul syllables, jamo extended B
        '\u{3100}'..='\u{312F}' | '\u{31A0}'..='\u{31BF}' => Some("zh"), // Bopomofo
        '\u{3000}'..='\u{30FF}' // CJK punctuation, hiragana, katakana
        | '\u{31F0}'..='\u{31FF}' // katakana phonetic extensions
        | '\u{3400}'..='\u{4DBF}' // CJK extension A
        | '\u{4E00}'..='\u{9FFF}' // CJK unified ideographs
        | '\u{F900}'..='\u{FAFF}' // CJK compatibility ideographs
        | '\u{FF00}'..='\u{FFEF}' => Some("ja"), // full- and half-width forms
        _ => None,
    }
}

/// Add the fonts kept from earlier visits when `text`, about to be drawn,
/// lacks a glyph; then tell the page when it needs a Chinese, Japanese
/// or Korean font. Ideographs that the Japanese font, once it has arrived,
/// still lacks ask for the Chinese one.
pub(crate) fn text_drawn(text: &str) {
    // Kept fonts are added between draws, not while text is measured, and
    // the page is asked only once they are in.
    if storage::adding_kept() {
        return;
    }
    if storage::has_kept() {
        let missing =
            |c: char| !c.is_whitespace() && !c.is_control() && !reshiki::style::has_glyph(c);
        if text.chars().any(missing) {
            storage::read_kept();
        }
        return;
    }
    if HOST.with_borrow(|host| host.on_missing_font.is_none()) {
        return;
    }
    // Lookups hold until a font is added or a request settles.
    let state = HOST.with_borrow(|host| {
        let settled = host.fonts_asked.iter().filter(|(_, done)| *done).count();
        (reshiki::style::font_generation(), settled)
    });
    for c in text.chars() {
        let Some(mut lang) = cjk_language(c) else {
            continue;
        };
        let known = HOST.with_borrow_mut(|host| {
            if host.checked.0 != state {
                host.checked = (state, Default::default());
            }
            !host.checked.1.insert(c)
        });
        if known {
            continue;
        }
        let asked = |lang: &str| {
            HOST.with_borrow(|host| {
                host.fonts_asked
                    .iter()
                    .find(|(asked, _)| *asked == lang)
                    .map(|(_, done)| *done)
            })
        };
        if lang == "ja"
            && let Some(done) = asked("ja")
        {
            let ideograph = matches!(c, '\u{3400}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}');
            // Until the Japanese request settles, its font may still draw
            // them.
            if !ideograph || !done {
                continue;
            }
            lang = "zh";
        }
        if asked(lang).is_some() || reshiki::style::has_glyph(c) {
            continue;
        }
        let (callback, instance) = HOST.with_borrow_mut(|host| {
            host.fonts_asked.push((lang, false));
            (host.on_missing_font.clone(), host.instance)
        });
        let Some(callback) = callback else {
            continue;
        };
        match callback.call1(&JsValue::NULL, &lang.into()) {
            // A promise settles once the font is added, or failed to load.
            Ok(result) => match result.dyn_into::<js_sys::Promise>() {
                Ok(loading) => wasm_bindgen_futures::spawn_local(async move {
                    let _ = wasm_bindgen_futures::JsFuture::from(loading).await;
                    if current_instance(instance) {
                        font_request_settled(lang);
                    }
                }),
                Err(_) => font_request_settled(lang),
            },
            Err(thrown) => {
                error(&format!("The missing font callback failed: {thrown:?}"));
                font_request_settled(lang);
            }
        }
    }
}

/// Add fonts kept from earlier visits; see [`Request::AddFonts`].
pub(crate) fn add_kept_fonts(fonts: Vec<(String, Vec<u8>)>) {
    storage::add_kept(fonts);
}

/// The page finished answering the request for `lang`'s font.
fn font_request_settled(lang: &str) {
    HOST.with_borrow_mut(|host| {
        for (asked, done) in &mut host.fonts_asked {
            if *asked == lang {
                *done = true;
            }
        }
    });
    // Text drawn meanwhile is looked up again.
    let _ = send(Request::Redraw);
}

/// Stop the editor and remove the DOM nodes it added.
#[wasm_bindgen]
pub fn destroy() -> Result<(), JsError> {
    let close = send(Request::Close);
    teardown();
    close
}

/// Retire listeners, workers, print handoffs, owned DOM nodes and host state.
pub(super) fn teardown() {
    recovery_writes().cancel.stop();
    xtb::set_xtb(None);
    HELD_PASTE.take();
    window_clipboard::set_contents(None);
    reshiki::printing::close_dialog();
    if let Some((_, cancel)) = HOST.with_borrow_mut(|host| host.load_cancel.take()) {
        cancel.stop();
    }
    reshiki::browser_worker::shutdown();
    // The page may reuse the element; its events keep their own keys.
    let swap = HOST.with_borrow_mut(|host| host.command_key.take());
    if let (Some(swap), Some(window)) = (swap, web_sys::window()) {
        for name in SWAPPED_EVENTS {
            let _ = window.remove_event_listener_with_callback_and_bool(
                name,
                swap.as_ref().unchecked_ref(),
                true,
            );
        }
    }
    if let Some(input_method) = HOST.with_borrow_mut(|host| host.input_method.take()) {
        ime::stop(input_method);
    }
    if let Some(status) = HOST.with_borrow_mut(|host| host.live_status.take()) {
        status.remove();
    }
    if let Some(canvas) = HOST.with_borrow_mut(|host| host.canvas.take()) {
        canvas.remove();
    }
    let paste = HOST.with_borrow_mut(|host| host.canvas_paste.take());
    if let (Some(paste), Some(window)) = (paste, web_sys::window()) {
        for (name, listener) in &paste {
            let _ = window.remove_event_listener_with_callback_and_bool(
                name,
                listener.as_ref().unchecked_ref(),
                true,
            );
        }
    }
    if let Some((query, listener)) = HOST.with_borrow_mut(|host| host.system_theme.take()) {
        let _ =
            query.remove_event_listener_with_callback("change", listener.as_ref().unchecked_ref());
    }
    let drops = HOST.with_borrow_mut(|host| host.drops.take());
    if let Some((element, drops)) = drops {
        for name in DRAG_EVENTS {
            let _ =
                element.remove_event_listener_with_callback(name, drops.as_ref().unchecked_ref());
        }
    }
    HOST.with_borrow_mut(|host| {
        host.requests = None;
        host.replies.clear();
        for (_, cancel) in host.exports.drain() {
            cancel.stop();
        }
        host.on_change = None;
        host.on_save = None;
        host.on_open = None;
        host.on_missing_font = None;
        host.on_dirty_change = None;
        host.on_title_change = None;
        host.on_tab_change = None;
        host.front = None;
        // The drawings are gone, so leaving the page loses nothing more.
        host.dirty = false;
    });
}

/// The app's subscriptions and the page's requests.
pub(crate) fn subscription(app: &App) -> Subscription<Message> {
    Subscription::batch([
        app.subscription(),
        Subscription::run(requests),
        // Refresh once Iced has opened its window.
        iced::window::open_events().map(|_| Message::Host(Request::Redraw)),
    ])
}

fn requests() -> impl iced::futures::Stream<Item = Message> {
    let receiver = HOST.with_borrow_mut(|host| host.receiver.take());
    stream::iter(receiver).flatten().map(Message::Host)
}

/// The app's update, then the page's callbacks for what changed: the drawing
/// in front, whether any tab has unsaved changes, and the title.
pub(crate) fn update(app: &mut App, message: Message) -> Task<Message> {
    // Once destroyed, suppress queued old messages and tasks (such as
    // Action::Prepared print handoffs) and only let Request::Close exit.
    if HOST.with_borrow(|host| host.requests.is_none()) {
        return if matches!(message, Message::Host(Request::Close)) {
            app.receive(message)
        } else {
            Task::none()
        };
    }
    let loaded = matches!(message, Message::Host(Request::Load { .. }));
    let task = app.receive(message);
    if HOST.with_borrow(|host| host.requests.is_none()) {
        return Task::none();
    }
    // Captions ask for fonts as they are drawn; the interface's names do here.
    for text in app.interface_text() {
        text_drawn(&text);
    }
    let revision = app.host_revision();
    let front = app.host_front();
    let (dirty, title) = (app.unsaved(), app.title());
    let status = app.accessible_status();
    // Record everything first, so a callback that asks the editor sees it.
    let (tab_changed, changed, dirty_changed, title_changed, sync_title) =
        HOST.with_borrow_mut(|host| {
            host.front = Some(front);
            // Iced resets the mounted canvas's inline CSS text on window open;
            // keep touch-action disabled on the actual mounted canvas.
            if let Some(canvas) = &host.canvas
                && canvas
                    .style()
                    .get_property_value("touch-action")
                    .ok()
                    .as_deref()
                    != Some("none")
            {
                let _ = canvas.style().set_property("touch-action", "none");
            }
            if let Some(live) = &host.live_status
                && live.text_content().as_deref() != Some(status.as_str())
            {
                live.set_text_content(Some(&status));
            }
            let previous = host.revision.replace(revision.clone());
            let tab_changed = previous
                .as_ref()
                .is_some_and(|previous| previous.0 != revision.0)
                .then(|| host.on_tab_change.clone())
                .flatten();
            let changed = previous
                .is_some_and(|previous| previous != revision)
                .then(|| host.on_change.clone())
                .flatten();
            let dirty = dirty && host.requests.is_some();
            let dirty_changed = (host.dirty != dirty)
                .then(|| host.on_dirty_change.clone())
                .flatten();
            host.dirty = dirty;
            let title_changed = host.title.as_ref() != Some(&title);
            if title_changed {
                host.title = Some(title.clone());
            }
            (
                tab_changed,
                changed,
                dirty_changed,
                title_changed.then(|| host.on_title_change.clone()),
                title_changed && host.sync_title,
            )
        });
    // The tab first, so a page saving on change saves under the new ID.
    if let Some(callback) = tab_changed {
        call(&callback, &revision.0.to_string().into(), "tab change");
    }
    if let Some(callback) = changed
        && HOST.with_borrow(|host| host.requests.is_some())
    {
        let change = js_sys::Object::new();
        for (key, value) in [
            (
                "source",
                JsValue::from(if loaded { "host" } else { "user" }),
            ),
            ("revision", revision.1.into()),
            ("document", revision.0.to_string().into()),
        ] {
            let _ = js_sys::Reflect::set(&change, &key.into(), &value);
        }
        call(&callback, &change, "change");
    }
    if let Some(callback) = dirty_changed
        && HOST.with_borrow(|host| host.requests.is_some())
    {
        call(&callback, &dirty.into(), "dirty change");
    }
    // winit's set_title only labels the canvas, so the page's title is set here.
    if sync_title
        && HOST.with_borrow(|host| host.requests.is_some())
        && let Some(document) = web_sys::window().and_then(|window| window.document())
    {
        document.set_title(&title);
    }
    if let Some(Some(callback)) = title_changed
        && HOST.with_borrow(|host| host.requests.is_some())
    {
        call(&callback, &title.into(), "title change");
    }
    if HOST.with_borrow(|host| host.requests.is_none()) {
        Task::none()
    } else {
        task
    }
}

/// Answer the page's waiting call.
pub(crate) fn reply(id: u64, answer: Result<Reply, String>) {
    if let Some(reply) = HOST.with_borrow_mut(|host| host.replies.remove(&id)) {
        let _ = reply.send(answer);
    }
}

/// Save a file as a download named after `path`.
pub(crate) fn download(path: &Path, bytes: &[u8]) -> Result<(), String> {
    const FAILED: &str = "Could not download the file";
    let window = web_sys::window().ok_or(FAILED)?;
    let document = window.document().ok_or(FAILED)?;
    let mime = match path.extension().and_then(|extension| extension.to_str()) {
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        Some("pdf") => "application/pdf",
        Some("mol") => "chemical/x-mdl-molfile",
        Some("rxn") => "chemical/x-mdl-rxnfile",
        Some("cdxml") => "chemical/x-cdxml",
        Some("glb") => "model/gltf-binary",
        Some("stl") => "model/stl",
        Some("smiles" | "smarts" | "rsmi" | "inchi") => "text/plain",
        _ => "application/octet-stream",
    };
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options)
        .map_err(|_| FAILED)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(|_| FAILED)?;
    let link: web_sys::HtmlAnchorElement = document
        .create_element("a")
        .map_err(|_| FAILED)?
        .dyn_into()
        .map_err(|_| FAILED)?;
    link.set_href(&url);
    link.set_download(
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Drawing"),
    );
    link.click();
    // Give the browser time to consume the URL, including a download prompt.
    let revoke = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    window
        .set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 30_000)
        .map_err(|_| FAILED)?;
    Ok(())
}

/// Open `url` in a new tab.
pub(crate) fn open_url(url: &str) -> Result<(), String> {
    web_sys::window()
        .ok_or("The page has no window")?
        .open_with_url_and_target(url, "_blank")
        .map(|_| ())
        .map_err(|_| "Could not open the link".into())
}

fn clipboard() -> Option<web_sys::Clipboard> {
    Some(web_sys::window()?.navigator().clipboard())
}

/// Put `text` on the system clipboard, where the page may write it. A refusal
/// is logged and returned, so Cut can keep what was not copied.
pub(crate) async fn write_text(text: String) -> Result<(), String> {
    const REFUSED: &str = "The browser did not allow clipboard access";
    let clipboard = clipboard().ok_or(REFUSED)?;
    if let Err(refused) = wasm_bindgen_futures::JsFuture::from(clipboard.write_text(&text)).await {
        error(&format!("Could not copy to the clipboard: {refused:?}"));
        return Err(REFUSED.into());
    }
    Ok(())
}
