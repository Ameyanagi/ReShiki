// The interactive editor: the desktop app built for the browser, mounted into
// a page element. The page and the editor share one thread and one WebAssembly
// instance, so a page holds one editor; embed.js puts more in iframes.
import load, * as wasm from "../dist/editor/reshiki.js";
import { loadFonts } from "./fonts.js";
import { createInitializer } from "./initialization.js";
import {
  MAX_XTB_REPLY_BYTES,
  MAX_XTB_REQUEST_BYTES,
  SET_XTB,
  abortAll,
  abortError,
  calculateOptions,
  isUint8Array,
  linkAbort,
  raceAbort,
  throwIfAborted,
  toUint8Array,
  validateXtb,
} from "./xtb.js";

const BINARY = new Set(["png", "pdf", "cdx"]);
const FIGURES = new Set(["svg", "png", "pdf"]);
const THEMES = new Set(["light", "dark", "system"]);
const CAPABILITIES = Symbol.for("reshiki.capabilities");
const encoder = new TextEncoder();
const decoder = new TextDecoder();

const hasHostControls = () => {
  try {
    return typeof wasm.hostControlsVersion === "function" && wasm.hostControlsVersion() >= 1;
  } catch {
    return false;
  }
};

// Heavy jobs such as naming load their own module in a worker, on first use.
const worker = () => new Worker(new URL("./worker.js", import.meta.url), { type: "module" });

export const initEditor = createInitializer({
  load,
  configureWorker: (factory, render) => wasm.setWorker(factory, render),
  worker,
  available: () => typeof Worker === "function",
});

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
  const { document, name, protectUnsaved } = options;
  if (document !== undefined && typeof document !== "string") {
    throw new TypeError("document must be a string");
  }
  if (name !== undefined && typeof name !== "string") {
    throw new TypeError("name must be a string");
  }
  if (protectUnsaved !== undefined && typeof protectUnsaved !== "boolean") {
    throw new TypeError("protectUnsaved must be a boolean");
  }
  return { document, name, protectUnsaved };
};

const focusOptions = (options) => {
  if (options === undefined) return undefined;
  if (typeof options !== "object" || options === null) {
    throw new TypeError("options must be an object");
  }
  const wire = {};
  if (options.preventScroll !== undefined) {
    if (typeof options.preventScroll !== "boolean") {
      throw new TypeError("preventScroll must be a boolean");
    }
    wire.preventScroll = options.preventScroll;
  }
  if (options.focusVisible !== undefined) {
    if (typeof options.focusVisible !== "boolean") {
      throw new TypeError("focusVisible must be a boolean");
    }
    wire.focusVisible = options.focusVisible;
  }
  return Object.keys(wire).length ? wire : undefined;
};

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
  if (options.readOnly !== undefined && typeof options.readOnly !== "boolean") {
    throw new TypeError("readOnly must be a boolean");
  }
  if (options.theme !== undefined && !THEMES.has(options.theme)) {
    throw new TypeError('theme must be "light", "dark", or "system"');
  }
  for (const hook of ["onSave", "onOpen", "onCrash"]) {
    if (options[hook] !== undefined && typeof options[hook] !== "function") {
      throw new TypeError(`${hook} must be a function`);
    }
  }
  let xtbProvider = validateXtb(options.xtb);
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
  const activeXtb = new Set();
  const guard = (promise) =>
    new Promise((resolve, reject) => {
      if (reason) reject(reason);
      else pending.add(reject);
      Promise.resolve(promise)
        .then(resolve, reject)
        .finally(() => pending.delete(reject));
    });
  const stop = (error) => {
    abortAll(activeXtb, error);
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
  let existingCanvases = new Set();
  let mountedCanvas = null;
  let hostControls = false;
  let hasXtbBridge = false;
  let xtbWired = false;
  const findCanvas = () => {
    const nodes = canvasesIn(element);
    for (let i = nodes.length - 1; i >= 0; i -= 1) {
      if (!existingCanvases.has(nodes[i])) return nodes[i];
    }
    return null;
  };
  try {
    await guard(initEditor(options.module));
    if (fatal) throw fatal;
    signal?.throwIfAborted();
    hostControls = hasHostControls();
    hasXtbBridge = typeof wasm.setXtb === "function";
    const unsupported = [];
    if (!hostControls) {
      if (options.readOnly === true) unsupported.push("readOnly");
      if (options.theme !== undefined) unsupported.push("theme");
    }
    if (typeof xtbProvider?.runJob === "function" && !hasXtbBridge) {
      unsupported.push("xtb");
    }
    if (unsupported.length) {
      throw new Error(`This editor build does not support ${unsupported.join(", ")}`);
    }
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
    existingCanvases = new Set(canvasesIn(element));
    const args = [element, data, options.format ?? "auto", onMissingFont, options.title === true];
    if (options.theme !== undefined) {
      args.push(options.name, options.readOnly, options.theme);
    } else if (options.readOnly !== undefined && hostControls) {
      args.push(options.name, options.readOnly);
    } else if (options.name !== undefined) {
      args.push(options.name);
    }
    await guard(wasm.mount(...args));
  } catch (error) {
    if (current === session && !fatal) current = undefined;
    throw state === "crashed" ? reason : error;
  }
  mountedCanvas = findCanvas();
  state = "live";
  lastDirty = wasm.isDirty();
  const canUndo = hostControls && typeof wasm.undo === "function";
  const canRedo = hostControls && typeof wasm.redo === "function";
  const editor = {
    // `signal` is private to <reshiki-editor>: an attribute reload it
    // abandons must not replace the drawing, so the module gets it too.
    load(data, format = "auto", options, signal) {
      return call(async () => {
        const { document: target, name, protectUnsaved } = loadOptions(options);
        if (protectUnsaved === true && !hostControls) {
          throw new Error("This editor build does not support protectUnsaved");
        }
        signal?.throwIfAborted();
        const result =
          protectUnsaved !== undefined && hostControls
            ? await wasm.load(bytes(data), format, target, name, signal, protectUnsaved)
            : signal !== undefined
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
    calculate(options) {
      return call(async () => {
        const { document: target, providerOptions, signal: calcSignal } = calculateOptions(options);
        const provider = xtbProvider;
        if (typeof provider?.calculate !== "function") {
          throw new Error("No xTB provider was configured");
        }
        const { controller, release } = linkAbort(activeXtb, calcSignal);
        try {
          const rsk = await raceAbort(
            editor.save("rsk", target === undefined ? undefined : { document: target }),
            controller.signal,
          );
          if (state !== "live") throw reason;
          throwIfAborted(controller.signal);
          if (encoder.encode(rsk).byteLength > MAX_XTB_REQUEST_BYTES) {
            throw new RangeError("xTB request exceeds 4 MiB");
          }
          const result = await raceAbort(
            provider.calculate({ rsk }, { ...providerOptions, signal: controller.signal }),
            controller.signal,
          );
          if (state !== "live") throw reason;
          throwIfAborted(controller.signal);
          return result;
        } finally {
          release();
        }
      });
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
    undo() {
      return call(async () => {
        if (!canUndo) throw new Error("This editor build does not support undo");
        await wasm.undo();
      });
    },
    redo() {
      return call(async () => {
        if (!canRedo) throw new Error("This editor build does not support redo");
        await wasm.redo();
      });
    },
    focus(options) {
      return call(async () => {
        const wire = focusOptions(options);
        const target =
          mountedCanvas &&
          mountedCanvas.isConnected !== false &&
          (typeof element.contains !== "function" || element.contains(mountedCanvas))
            ? mountedCanvas
            : (mountedCanvas = findCanvas());
        if (typeof target?.focus !== "function") {
          throw new Error("The editor canvas is not available");
        }
        if (wire === undefined) target.focus();
        else target.focus(wire);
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
      mountedCanvas = null;
      xtbProvider = undefined;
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
          if (xtbWired) {
            xtbWired = false;
            wasm.setXtb();
          }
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
  const makeXtbCallback = (provider) => async (request, jobSignal) => {
    if (state !== "live") throw reason;
    if (!isUint8Array(request)) {
      throw new TypeError("xTB request must be a Uint8Array");
    }
    const payload = toUint8Array(request);
    if (payload.byteLength > MAX_XTB_REQUEST_BYTES) {
      throw new RangeError("xTB request exceeds 4 MiB");
    }
    const { controller, release } = linkAbort(activeXtb, jobSignal);
    try {
      const reply = await guard(
        raceAbort(provider.runJob(payload, { signal: controller.signal }), controller.signal),
      );
      if (state !== "live") throw reason;
      throwIfAborted(controller.signal);
      if (!isUint8Array(reply)) {
        throw new TypeError("xtb.runJob must return a Uint8Array");
      }
      const output = toUint8Array(reply);
      if (output.byteLength > MAX_XTB_REPLY_BYTES) {
        throw new RangeError("xTB response exceeds 64 MiB");
      }
      return output;
    } finally {
      release();
    }
  };
  const applyXtb = (nextProvider) => {
    const validated = validateXtb(nextProvider);
    if (validated === xtbProvider) return;
    const wantsBridge = typeof validated?.runJob === "function";
    if (wantsBridge && !hasXtbBridge) {
      throw new Error("This editor build does not support xtb");
    }
    abortAll(activeXtb, abortError("The xTB provider changed"));
    if (wantsBridge) {
      wasm.setXtb(makeXtbCallback(validated));
      xtbWired = true;
    } else if (xtbWired) {
      wasm.setXtb();
      xtbWired = false;
    }
    xtbProvider = validated;
  };
  if (typeof xtbProvider?.runJob === "function") {
    try {
      wasm.setXtb(makeXtbCallback(xtbProvider));
      xtbWired = true;
    } catch (error) {
      editor.destroy();
      throw error;
    }
  }
  if (options.onChange) editor.onChange(options.onChange);
  if (options.onDirtyChange) editor.onDirtyChange(options.onDirtyChange);
  if (options.onTitleChange) editor.onTitleChange(options.onTitleChange);
  if (options.onTabChange) editor.onTabChange(options.onTabChange);
  Object.defineProperty(editor, SET_XTB, {
    value(nextProvider) {
      if (state !== "live") throw reason;
      applyXtb(nextProvider);
    },
  });
  Object.defineProperty(editor, CAPABILITIES, {
    value: Object.freeze({
      readOnly: hostControls && options.readOnly === true,
      theme: hostControls && options.theme !== undefined,
      protectUnsaved: hostControls,
      undo: canUndo,
      redo: canRedo,
      focus: true,
      xtb: xtbWired,
    }),
  });
  return editor;
}
