// <reshiki-editor>: the editor as a custom element. Importing this module
// defines it. The element fills its own box, so give it a size.
//
//   <reshiki-editor src="caffeine.mol" format="mol" style="height: 600px">
//
// `fonts` lists font URLs separated by spaces, `cjk-font` is the CJK fallback's
// URL or "false" for none, `read-only` mounts read-only, and `theme` sets the
// initial theme ("light", "dark", or "system"). It fires `ready` once the
// editor runs, `change` after each edit, `error` for recoverable font or `src`
// load errors, and `crash` (`ErrorEvent`) for a fatal runtime crash, and has
// the editor's load, save, exportImage, documents, markSaved, undo and redo
// methods plus native synchronous focus(). Changing `src` or `format`
// afterwards loads the drawing again, after a cancelable `beforeload`.
import { mount } from "./editor.js";
import {
  SET_XTB,
  abortAll,
  abortError,
  calculateOptions,
  linkAbort,
  raceAbort,
  throwIfAborted,
  validateXtb,
} from "./xtb.js";

const canvasesIn = (root) => {
  if (typeof root?.querySelectorAll === "function") {
    return [...root.querySelectorAll("canvas")];
  }
  if (typeof root?.querySelector === "function") {
    const found = root.querySelector("canvas");
    return found ? [found] : [];
  }
  return [];
};

// Tracks an in-flight mount() across <reshiki-editor> instances so replacing a
// still-mounting element with another waits for the disconnected owner's mount
// to finish and destroy itself before claiming the page's single editor slot.
let pendingMount;
// Tracks scheduled disconnect microtasks so inserting a replacement before
// removing the previous element in the same synchronous turn still lets the
// previous element's teardown run first.
const pendingTeardowns = new Set();

export class ReshikiEditor extends HTMLElement {
  static observedAttributes = ["src", "format"];

  #editor;
  #mounted;
  #canvas;
  #xtb;
  #pendingCalculates = new Set();
  // Incremented on each start and real disconnect so stale fetches, mounts,
  // reloads and callbacks from an earlier connection never affect a newer one.
  #session = 0;
  // Counts attribute changes, so a slow fetch never replaces a later one.
  #loads = 0;
  #changed = false;
  #startFailed = false;
  #crashed = false;
  #crashError;
  // Stops the first file's fetch, and any in-flight reload fetch.
  #abort;
  #reloadAbort;
  // Stops a mount that is still downloading when the element is removed.
  #mountAbort;
  #started = 0;

  connectedCallback() {
    if (Object.prototype.hasOwnProperty.call(this, "xtb")) {
      const preUpgrade = this.xtb;
      delete this.xtb;
      this.xtb = preUpgrade;
    }
    if (this.#editor && !this.#startFailed) return;
    if (!this.style.display) this.style.display = "block";
    this.#run();
  }

  get xtb() {
    return this.#xtb;
  }

  set xtb(value) {
    const validated = validateXtb(value, { allowNull: true });
    if (validated === this.#xtb) return;
    if (this.#mounted && !this.#crashed) {
      this.#mounted[SET_XTB]?.(validated);
    }
    abortAll(this.#pendingCalculates, abortError("The xTB provider changed"));
    this.#xtb = validated;
  }

  #run() {
    const session = ++this.#session;
    this.#startFailed = false;
    this.#crashed = false;
    this.#crashError = undefined;
    this.#mounted = undefined;
    this.#canvas = undefined;
    const promise = this.#start(session);
    this.#editor = promise;
    promise.catch((error) => {
      if (session === this.#session && this.isConnected && !this.#crashed) {
        this.#startFailed = true;
        this.#error(error);
      }
    });
  }

  #error(error) {
    const err = error instanceof Error ? error : new Error(String(error));
    this.dispatchEvent(new ErrorEvent("error", { error: err, message: err.message }));
  }

  #crash(session, error) {
    if (session !== this.#session || this.#crashed) return;
    const err = error instanceof Error ? error : new Error(String(error ?? "The editor crashed"));
    this.#crashed = true;
    this.#crashError = err;
    abortAll(this.#pendingCalculates, err);
    this.#abort?.abort();
    this.#abort = undefined;
    this.#reloadAbort?.abort();
    this.#reloadAbort = undefined;
    this.dispatchEvent(new ErrorEvent("crash", { error: err, message: err.message }));
  }

  #teardown() {
    this.#session += 1;
    this.#loads += 1;
    this.#changed = false;
    this.#startFailed = false;
    this.#crashed = false;
    this.#crashError = undefined;
    abortAll(this.#pendingCalculates, new Error("The editor was removed"));
    this.#abort?.abort();
    this.#abort = undefined;
    this.#reloadAbort?.abort();
    this.#reloadAbort = undefined;
    this.#mountAbort?.abort(new Error("The editor was removed"));
    this.#mountAbort = undefined;
    const mounted = this.#mounted;
    this.#mounted = undefined;
    this.#canvas = undefined;
    this.#editor = undefined;
    try {
      mounted?.destroy();
    } catch {
      // Destruction of a crashed or already-torn-down editor is best-effort.
    }
  }

  // A move disconnects and reconnects the element at once; only stop the
  // editor and abort in-flight loads if it is still out of the page afterwards.
  disconnectedCallback() {
    const session = this.#session;
    const done = Promise.resolve().then(() => {
      pendingTeardowns.delete(done);
      if (this.isConnected || session !== this.#session) return;
      this.#teardown();
    });
    pendingTeardowns.add(done);
  }

  // The browser also reports the attributes the element starts with; those
  // are read by #start. `src` and `format` set together load once.
  attributeChangedCallback(_name, before, now) {
    if (!this.#editor || (before === now && !this.#startFailed)) return;
    if (this.#crashed) return;
    const session = this.#session;
    this.#loads += 1;
    this.#abort?.abort();
    this.#reloadAbort?.abort();
    this.#reloadAbort = undefined;
    if (this.#changed) return;
    this.#changed = true;
    queueMicrotask(() => {
      this.#changed = false;
      if (session !== this.#session || this.#crashed) return;
      this.#reload(session).catch((error) => {
        if (session === this.#session && this.isConnected && !this.#crashed) this.#error(error);
      });
    });
  }

  async #reload(session) {
    const load = this.#loads;
    // Whether no later change, crash, or removal from the page overtook this one.
    const current = () =>
      session === this.#session && load === this.#loads && this.isConnected && !this.#crashed;
    const src = this.getAttribute("src");
    const format = this.getAttribute("format") ?? "auto";
    let editor;
    try {
      editor = await this.#editor;
    } catch {
      // The editor never started, for example on a src that answered 404,
      // and reported it then. Start it with the current attributes.
      if (current()) this.#run();
      return;
    }
    if (!current() || !src) return;
    // The start itself took a change made while its first file was on the way.
    if (load === this.#started) return;
    const controller = new AbortController();
    this.#reloadAbort = controller;
    try {
      const data = await this.#fetch(src, controller.signal);
      if (!current()) return;
      // load() replaces the drawing in front without asking, so the page gets
      // to keep one with unsaved changes. It is asked once the file is here,
      // so edits made while it was fetched count.
      const asked = new CustomEvent("beforeload", {
        cancelable: true,
        detail: { src, format, dirty: editor.isDirty() },
      });
      if (this.dispatchEvent(asked) && current()) {
        const name = this.getAttribute("name");
        await editor.load(data, format, name === null ? undefined : { name }, controller.signal);
      }
    } catch (error) {
      if (current()) throw error;
    } finally {
      if (this.#reloadAbort === controller) this.#reloadAbort = undefined;
    }
  }

  async #fetch(src, signal) {
    const response = await fetch(src, { signal });
    if (!response.ok) throw new Error(`Could not load ${src}: HTTP ${response.status}`);
    return new Uint8Array(await response.arrayBuffer());
  }

  async #start(session) {
    const active = () => session === this.#session && this.isConnected && !this.#crashed;
    let load, data, format;
    // A src or format changed while the file is on its way starts over with
    // the new pair, without waiting for the old file.
    do {
      if (!active()) throw new Error("The editor was removed");
      load = this.#loads;
      const src = this.getAttribute("src");
      format = this.getAttribute("format") ?? "auto";
      const controller = new AbortController();
      this.#abort = controller;
      data = src
        ? await this.#fetch(src, controller.signal).catch((error) => {
            if (session !== this.#session || !this.isConnected) {
              throw new Error("The editor was removed");
            }
            if (load === this.#loads) throw error;
          })
        : undefined;
      if (this.#abort === controller) this.#abort = undefined;
      if (!active()) throw new Error("The editor was removed");
    } while (load !== this.#loads);
    this.#started = load;
    // Let a different element removed by the same DOM update (in either
    // remove-before-insert or insert-before-remove order) release the editor
    // slot. A synchronous move of this node still keeps its editor.
    await Promise.resolve();
    if (!active()) throw new Error("The editor was removed");
    while (pendingTeardowns.size || pendingMount?.disconnected()) {
      if (pendingTeardowns.size) {
        await Promise.all(pendingTeardowns);
      } else {
        await pendingMount.done;
      }
      if (!active()) throw new Error("The editor was removed");
    }
    const cjkFont = this.getAttribute("cjk-font");
    const name = this.getAttribute("name");
    const readOnlyAttr = this.getAttribute("read-only");
    const readOnly =
      readOnlyAttr === null
        ? undefined
        : readOnlyAttr === "" || readOnlyAttr === "true" || readOnlyAttr === "read-only"
          ? true
          : readOnlyAttr === "false"
            ? false
            : readOnlyAttr;
    const theme = this.getAttribute("theme");
    let doneMounting;
    const entry = {
      disconnected: () => !active(),
      done: new Promise((resolve) => (doneMounting = resolve)),
    };
    if (!pendingMount) pendingMount = entry;
    const controller = new AbortController();
    this.#mountAbort = controller;
    let editor;
    let mountedCanvas;
    try {
      const mountXtb = this.#xtb;
      const options = {
        data,
        format,
        ...(name === null ? {} : { name }),
        ...(readOnly === undefined ? {} : { readOnly }),
        ...(theme === null ? {} : { theme }),
        ...(mountXtb === undefined ? {} : { xtb: mountXtb }),
        fonts: this.getAttribute("fonts")?.split(/\s+/).filter(Boolean),
        cjkFont: cjkFont === "false" ? false : (cjkFont ?? undefined),
        onChange: (detail) => {
          if (session !== this.#session) return;
          this.dispatchEvent(
            detail === undefined ? new Event("change") : new CustomEvent("change", { detail }),
          );
        },
        onError: (error) => {
          if (session !== this.#session) return;
          this.#error(error);
        },
        onCrash: (error) => this.#crash(session, error),
      };
      const existingCanvases = new Set(canvasesIn(this));
      editor = await mount(this, options, controller.signal);
      if (!active()) {
        try {
          editor.destroy();
        } catch {
          // Already destroyed or crashed.
        }
        throw new Error("The editor was removed");
      }
      if (this.#xtb !== mountXtb) {
        try {
          editor[SET_XTB]?.(this.#xtb);
        } catch (error) {
          try {
            editor.destroy();
          } catch {
            // Already destroyed or crashed.
          }
          throw error;
        }
      }
      const canvases = canvasesIn(this);
      for (let i = canvases.length - 1; i >= 0; i -= 1) {
        if (!existingCanvases.has(canvases[i])) {
          mountedCanvas = canvases[i];
          break;
        }
      }
    } finally {
      if (this.#mountAbort === controller) this.#mountAbort = undefined;
      if (pendingMount === entry) pendingMount = undefined;
      doneMounting();
    }
    this.#mounted = editor;
    this.#canvas = mountedCanvas;
    this.dispatchEvent(new Event("ready"));
    return editor;
  }

  /** Resolves once the editor runs; rejects if it could not start. */
  get ready() {
    return this.#editor ?? Promise.reject(new Error("The element is not in a page"));
  }

  async #liveEditor() {
    if (this.#crashed) throw this.#crashError;
    const editor = await this.ready;
    if (this.#crashed) throw this.#crashError;
    return editor;
  }

  async load(data, format, options) {
    return (await this.#liveEditor()).load(data, format, options);
  }

  async save(format, options) {
    return (await this.#liveEditor()).save(format, options);
  }

  async exportImage(format, options) {
    return (await this.#liveEditor()).exportImage(format, options);
  }

  calculate(options) {
    if (this.#crashed) return Promise.reject(this.#crashError);
    if (this.#mounted) return this.#mounted.calculate(options);
    let parsed;
    try {
      parsed = calculateOptions(options);
    } catch (error) {
      return Promise.reject(error);
    }
    let linked;
    try {
      linked = linkAbort(this.#pendingCalculates, parsed.signal);
    } catch (error) {
      return Promise.reject(error);
    }
    const { controller, release } = linked;
    const providerAtCall = this.#xtb;
    return (async () => {
      try {
        const editor = await raceAbort(this.#liveEditor(), controller.signal);
        if (this.#crashed) throw this.#crashError;
        throwIfAborted(controller.signal);
        if (this.#xtb !== providerAtCall) {
          throw abortError("The xTB provider changed");
        }
        const forwarded = {
          ...(parsed.document === undefined ? {} : { document: parsed.document }),
          ...parsed.providerOptions,
          signal: controller.signal,
        };
        return await editor.calculate(forwarded);
      } finally {
        release();
      }
    })();
  }

  async documents() {
    return (await this.#liveEditor()).documents();
  }

  async markSaved(options) {
    return (await this.#liveEditor()).markSaved(options);
  }

  async undo() {
    return (await this.#liveEditor()).undo();
  }

  async redo() {
    return (await this.#liveEditor()).redo();
  }

  focus(options) {
    if (this.#mounted && !this.#crashed) {
      const canvas =
        this.#canvas &&
        this.#canvas.isConnected !== false &&
        (typeof this.contains !== "function" || this.contains(this.#canvas))
          ? this.#canvas
          : this.querySelector?.("canvas");
      if (typeof canvas?.focus === "function") {
        if (options === undefined) canvas.focus();
        else canvas.focus(options);
        return;
      }
    }
    if (typeof super.focus === "function") {
      if (options === undefined) super.focus();
      else super.focus(options);
    }
  }
}

if (!customElements.get("reshiki-editor")) {
  customElements.define("reshiki-editor", ReshikiEditor);
}
