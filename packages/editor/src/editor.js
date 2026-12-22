// The interactive editor: the desktop app built for the browser, mounted into
// a page element. The page and the editor share one thread and one WebAssembly
// instance, so a page holds one editor; embed.js puts more in iframes.
import load, * as wasm from "../dist/editor/reshiki.js";
import { loadFonts } from "./fonts.js";
import { createInitializer } from "./initialization.js";

const BINARY = new Set(["png", "pdf", "cdx"]);
const FIGURES = new Set(["svg", "png", "pdf"]);
const encoder = new TextEncoder();
const decoder = new TextDecoder();

// Heavy jobs such as naming load their own module in a worker, on first use.
const worker = () => new Worker(new URL("./worker.js", import.meta.url), { type: "module" });

export const initEditor = createInitializer({
  load,
  configureWorker: (factory, render) => wasm.setWorker(factory, render),
  worker,
  available: () => typeof Worker === "function",
});

const isUint8Array = (value) =>
  value instanceof Uint8Array ||
  (ArrayBuffer.isView(value) && Object.prototype.toString.call(value) === "[object Uint8Array]");

const bytes = (data) => (typeof data === "string" ? encoder.encode(data) : data);

const documentOption = (options) => {
  if (options === undefined) return undefined;
  if (typeof options !== "object" || options === null) {
    throw new TypeError("options must be an object");
  }
  const { document } = options;
  if (document !== undefined && typeof document !== "string") {
    throw new TypeError("document must be a string");
  }
  return document;
};

const loadOptions = (options) => {
  if (options === undefined) return {};
  if (typeof options !== "object" || options === null) {
    throw new TypeError("options must be an object");
  }
  const { document, name } = options;
  if (document !== undefined && typeof document !== "string") {
    throw new TypeError("document must be a string");
  }
  if (name !== undefined && typeof name !== "string") {
    throw new TypeError("name must be a string");
  }
  return { document, name };
};

const markSavedOptions = (options) => {
  if (options === undefined) return {};
  if (typeof options !== "object" || options === null) {
    throw new TypeError("options must be an object");
  }
  const { document, revision } = options;
  if (document !== undefined && typeof document !== "string") {
    throw new TypeError("document must be a string");
  }
  if (revision !== undefined && typeof revision !== "string") {
    throw new TypeError("revision must be a string");
  }
  return { document, revision };
};

const normalizeOpenResult = (result) => {
  if (result == null) return null;
  if (typeof result !== "object" || Array.isArray(result)) {
    throw new TypeError("onOpen must return null or an object with data");
  }
  const { data, format = "auto", name } = result;
  if (typeof data !== "string" && !isUint8Array(data)) {
    throw new TypeError("onOpen result data must be a string or Uint8Array");
  }
  if (typeof format !== "string") {
    throw new TypeError("format must be a string");
  }
  if (name !== undefined && typeof name !== "string") {
    throw new TypeError("name must be a string");
  }
  const output =
    typeof data === "string"
      ? encoder.encode(data)
      : data instanceof Uint8Array
        ? data
        : new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  return name === undefined ? { data: output, format } : { data: output, format, name };
};

// The editor holding the page's one instance, from the start of mount() until
// destroy(), so a second mount cannot start meanwhile or take its handlers.
let current;
// The first panic or fatal runner error. The instance stays trapped, so
// nothing calls into it again and the page must be reloaded.
let fatal;
const onFatal = (message) => {
  if (fatal) return;
  fatal = new Error(
    `ReShiki stopped after an internal error: ${message}. Reload the page, or replace the frame, to use the editor again.`,
  );
  fatal.name = "ReshikiCrashError";
  current?.crash(fatal);
};
const warnBeforeUnload = (event) => {
  event.preventDefault();
  event.returnValue = "";
};

// `signal` is private to <reshiki-editor>: removing the element during startup
// frees the page for a replacement without waiting for downloads.
export async function mount(element, options = {}, signal) {
  if (options === null || typeof options !== "object") {
    throw new TypeError("options must be an object");
  }
  if (options.name !== undefined && typeof options.name !== "string") {
    throw new TypeError("name must be a string");
  }
  for (const hook of ["onSave", "onOpen", "onCrash"]) {
    if (options[hook] !== undefined && typeof options[hook] !== "function") {
      throw new TypeError(`${hook} must be a function`);
    }
  }
  if (fatal) throw fatal;
  if (current) {
    throw new Error("ReShiki is already mounted on this page; use an iframe for another editor");
  }
  // Each event's callbacks; the module holds one function per event.
  const listeners = { change: [], dirty: [], title: [], tab: [], crash: [] };
  // mounting, live, crashed or destroyed.
  let state = "mounting";
  let reason;
  let lastDirty = false;
  // A shared pending promise would retain every completed export until the
  // editor closes. Keep only the calls that can still be cancelled.
  const pending = new Set();
  const guard = (promise) =>
    new Promise((resolve, reject) => {
      if (reason) reject(reason);
      else pending.add(reject);
      Promise.resolve(promise)
        .then(resolve, reject)
        .finally(() => pending.delete(reject));
    });
  const stop = (error) => {
    for (const reject of pending) reject(error);
    pending.clear();
  };
  const session = {
    crash(error) {
      if (state === "destroyed") return;
      state = "crashed";
      reason = error;
      stop(error);
      if (lastDirty) globalThis.addEventListener?.("beforeunload", warnBeforeUnload);
      const notify = listeners.crash;
      for (const event of Object.keys(listeners)) listeners[event] = [];
      for (const { callback } of notify) report(callback, error);
    },
  };
  const report = (callback, ...args) => {
    try {
      callback(...args);
    } catch (error) {
      console.error(error);
    }
  };
  const subscribe = (event, callback) => {
    if (state === "destroyed" || state === "crashed") return () => {};
    const entry = { callback };
    listeners[event] = [...listeners[event], entry];
    return () => {
      listeners[event] = listeners[event].filter((item) => item !== entry);
    };
  };
  const emit = (event, ...args) => {
    for (const { callback } of listeners[event]) {
      if (state !== "live") return;
      report(callback, ...args);
    }
  };
  // Calls into the instance only while this editor is live.
  const call = async (task) => {
    if (state !== "live") throw reason;
    return guard(task());
  };
  if (options.onCrash) listeners.crash.push({ callback: options.onCrash });
  const abandon = () => {
    if (state !== "mounting") return;
    state = "destroyed";
    reason = signal.reason;
    stop(reason);
  };
  signal?.throwIfAborted();
  signal?.addEventListener("abort", abandon, { once: true });
  current = session;
  try {
    await guard(initEditor(options.module));
    if (fatal) throw fatal;
    signal?.throwIfAborted();
    // Older modules have no crash report.
    wasm.onCrash?.(onFatal);
    // The drawing is read before the editor starts, so data that cannot be read
    // rejects here and the page can mount again.
    const data = options.data === undefined ? undefined : bytes(options.data);
    // A font fetched after this editor ends never reaches the instance.
    const fonts = {
      addFont(font) {
        if (state === "mounting" || state === "live") wasm.addFont(font);
      },
    };
    const onMissingFont = await guard(loadFonts(fonts, options, globalThis, signal));
    signal?.throwIfAborted();
    // The module cannot stop its own start, so from here the element waits for
    // it and then destroys the editor.
    signal?.removeEventListener("abort", abandon);
    const args = [element, data, options.format ?? "auto", onMissingFont, options.title === true];
    if (options.name !== undefined) args.push(options.name);
    await guard(wasm.mount(...args));
  } catch (error) {
    if (current === session && !fatal) current = undefined;
    throw state === "crashed" ? reason : error;
  }
  state = "live";
  lastDirty = wasm.isDirty();
  const editor = {
    // `signal` is private to <reshiki-editor>: an attribute reload it
    // abandons must not replace the drawing, so the module gets it too.
    load(data, format = "auto", options, signal) {
      return call(async () => {
        const { document: target, name } = loadOptions(options);
        signal?.throwIfAborted();
        const result =
          signal !== undefined
            ? await wasm.load(bytes(data), format, target, name, signal)
            : name !== undefined
              ? await wasm.load(bytes(data), format, target, name)
              : target !== undefined
                ? await wasm.load(bytes(data), format, target)
                : await wasm.load(bytes(data), format);
        try {
          signal?.throwIfAborted();
          return { warnings: [...result.warnings] };
        } finally {
          if (!fatal) result.free();
        }
      });
    },
    save(format = "rsk", options) {
      return call(async () => {
        const target = documentOption(options);
        const output =
          target === undefined ? await wasm.save(format) : await wasm.save(format, target);
        return BINARY.has(format) ? output : decoder.decode(output);
      });
    },
    exportImage(format = "svg", options) {
      if (!FIGURES.has(format)) {
        return Promise.reject(new Error(`Unknown image format ${format}`));
      }
      return editor.save(format, options);
    },
    documents() {
      return call(async () => JSON.parse(await wasm.documents()));
    },
    markSaved(options) {
      return call(async () => {
        const { document: target, revision } = markSavedOptions(options);
        if (revision !== undefined) {
          await wasm.markSaved(target, revision);
        } else if (target !== undefined) {
          await wasm.markSaved(target);
        } else {
          await wasm.markSaved();
        }
      });
    },
    onChange(callback) {
      return subscribe("change", callback);
    },
    isDirty() {
      if (state === "live") lastDirty = wasm.isDirty();
      return state === "destroyed" ? false : lastDirty;
    },
    onDirtyChange(callback) {
      return subscribe("dirty", callback);
    },
    onTitleChange(callback) {
      return subscribe("title", callback);
    },
    onTabChange(callback) {
      return subscribe("tab", callback);
    },
    onCrash(callback) {
      if (state === "crashed") {
        let subscribed = true;
        queueMicrotask(() => {
          if (subscribed && state === "crashed") report(callback, reason);
        });
        return () => {
          subscribed = false;
        };
      }
      return subscribe("crash", callback);
    },
    destroy() {
      if (state === "destroyed") return;
      const crashed = state === "crashed";
      state = "destroyed";
      reason = new Error("The editor was destroyed");
      stop(reason);
      for (const event of Object.keys(listeners)) listeners[event] = [];
      if (current === session) current = undefined;
      globalThis.removeEventListener?.("beforeunload", warnBeforeUnload);
      try {
        if (!crashed) {
          // A later editor without hooks gets the browser's pickers back.
          if (saveHook) wasm.onSave();
          if (openHook) wasm.onOpen();
          wasm.destroy();
        }
      } finally {
        element.replaceChildren();
      }
    },
  };
  // Registered for every mount, replacing an earlier editor's handlers.
  wasm.onChange((detail) => (detail === undefined ? emit("change") : emit("change", detail)));
  wasm.onDirtyChange((dirty) => {
    if (state !== "live") return;
    lastDirty = dirty;
    emit("dirty", dirty);
  });
  wasm.onTitleChange((title) => emit("title", title));
  wasm.onTabChange((id) => emit("tab", id));
  const saveHook = options.onSave;
  const openHook = options.onOpen;
  if (saveHook) {
    wasm.onSave(async (format, output, details) => {
      if (state !== "live") return false;
      const saved = await saveHook(format, output, details);
      if (state !== "live") return false;
      if (typeof saved !== "boolean") {
        throw new TypeError("onSave must return a boolean");
      }
      return saved;
    });
  }
  if (openHook) {
    wasm.onOpen(async () => {
      if (state !== "live") return null;
      const opened = await openHook();
      if (state !== "live" || opened == null) return null;
      return normalizeOpenResult(opened);
    });
  }
  if (options.onChange) editor.onChange(options.onChange);
  if (options.onDirtyChange) editor.onDirtyChange(options.onDirtyChange);
  if (options.onTitleChange) editor.onTitleChange(options.onTitleChange);
  if (options.onTabChange) editor.onTabChange(options.onTabChange);
  return editor;
}
