// The editor in an iframe, for style isolation or several editors on a page.
// By default, embed() creates a same-origin srcdoc iframe that loads the
// package's bundled frame runtime and WebAssembly assets via literal
// new URL(..., import.meta.url) references so bundlers (Vite, webpack) emit
// them automatically. An explicit frameUrl loads that page with frame.src.
import {
  MAX_PENDING_XTB_JOBS,
  MAX_XTB_REPLY_BYTES,
  MAX_XTB_REQUEST_BYTES,
  abortAll,
  abortError,
  calculateOptions,
  isUint8Array,
  linkAbort,
  raceAbort,
  throwIfAborted,
  toExactUint8Array,
  toUint8Array,
  validateXtb,
} from "./xtb.js";

const FRAME_SCRIPT = new URL("../dist/frame.js", import.meta.url);
const FRAME_WORKER = new URL("../dist/frame-worker.js", import.meta.url);
const EDITOR_WASM = new URL("../dist/editor/reshiki_bg.wasm", import.meta.url);
const WORKER_WASM = new URL("../dist/worker/reshiki_web_worker_bg.wasm", import.meta.url);
const THEMES = new Set(["light", "dark", "system"]);
const encoder = new TextEncoder();

const escapeAttr = (value) =>
  String(value)
    .replaceAll("&", "&amp;")
    .replaceAll('"', "&quot;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;");

const validOrigin = (value) => {
  if (typeof value !== "string" || !value || value === "null") return undefined;
  try {
    const origin = new URL(value).origin;
    return origin === "null" ? undefined : origin;
  } catch {
    return undefined;
  }
};

// Prefer the environment's actual security origin (globalThis.origin) so a
// sandboxed HTTPS document whose location.href is https://... but whose
// window.origin is "null" is treated as opaque, while about:srcdoc/about:blank
// hosts that inherit a real origin keep it.
const resolveHostOrigin = () => {
  if (typeof globalThis.origin === "string" && globalThis.origin) {
    return validOrigin(globalThis.origin);
  }
  if (location.origin === "null") return undefined;
  return validOrigin(location.origin) ?? validOrigin(location.href);
};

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

const changeDetail = (detail) => {
  if (
    typeof detail !== "object" ||
    detail === null ||
    (detail.source !== "user" && detail.source !== "host") ||
    typeof detail.revision !== "string" ||
    typeof detail.document !== "string"
  ) {
    return undefined;
  }
  return {
    source: detail.source,
    revision: detail.revision,
    document: detail.document,
  };
};

const saveDetails = (details) => {
  if (
    typeof details !== "object" ||
    details === null ||
    typeof details.saveAs !== "boolean" ||
    typeof details.name !== "string" ||
    typeof details.document !== "string" ||
    typeof details.revision !== "string"
  ) {
    return undefined;
  }
  return {
    saveAs: details.saveAs,
    name: details.name,
    document: details.document,
    revision: details.revision,
  };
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

export function embed(element, options = {}) {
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
  if (options.onSave !== undefined && typeof options.onSave !== "function") {
    throw new TypeError("onSave must be a function");
  }
  if (options.onOpen !== undefined && typeof options.onOpen !== "function") {
    throw new TypeError("onOpen must be a function");
  }
  if (options.onCrash !== undefined && typeof options.onCrash !== "function") {
    throw new TypeError("onCrash must be a function");
  }
  let xtbProvider = validateXtb(options.xtb);
  const hasXtbRunJob = typeof xtbProvider?.runJob === "function";
  const hasXtbCalculate = typeof xtbProvider?.calculate === "function";
  const hostOrigin = resolveHostOrigin();
  const locationOrigin = validOrigin(location.href);
  const baseHref = locationOrigin
    ? location.href
    : validOrigin(document.baseURI)
      ? document.baseURI
      : hostOrigin
        ? `${hostOrigin}/`
        : location.href;
  const hooks = [];
  if (options.onSave) hooks.push("save");
  if (options.onOpen) hooks.push("open");
  if (hasXtbRunJob) hooks.push("xtb");
  let targetOrigin;
  let frameSrc;
  let frameSrcdoc;
  let startupError;
  if (!hostOrigin) {
    startupError = new Error(
      "embed() requires a non-opaque page origin; serve the page over HTTP(S) without an opaque sandbox",
    );
  } else if (options.frameUrl !== undefined) {
    const frameUrl = new URL(options.frameUrl, baseHref);
    targetOrigin = validOrigin(frameUrl.origin);
    if (!targetOrigin) {
      startupError = new Error("The editor frame URL must have a non-opaque origin");
    } else {
      // The frame fetches fonts itself, so it gets their full URLs.
      const fonts = (options.fonts ?? []).map((font) => new URL(font, baseHref).href);
      const cjkFont = options.cjkFont ? new URL(options.cjkFont, baseHref).href : options.cjkFont;
      if (fonts.length || cjkFont !== undefined) {
        frameUrl.searchParams.set("fonts", JSON.stringify({ fonts, cjkFont }));
      }
      if (options.name !== undefined) {
        frameUrl.searchParams.set("name", options.name);
      }
      if (options.readOnly === true) {
        frameUrl.searchParams.set("readOnly", "true");
      } else if (options.readOnly === false) {
        frameUrl.searchParams.delete("readOnly");
      }
      if (options.theme !== undefined) {
        frameUrl.searchParams.set("theme", options.theme);
      }
      if (hooks.length) {
        frameUrl.searchParams.set("hooks", hooks.join(","));
      } else {
        frameUrl.searchParams.delete("hooks");
      }
      frameSrc = frameUrl.href;
    }
  } else {
    // The frame fetches fonts itself, so it gets their full URLs.
    const fonts = (options.fonts ?? []).map((font) => new URL(font, baseHref).href);
    const cjkFont = options.cjkFont ? new URL(options.cjkFont, baseHref).href : options.cjkFont;
    const params = new URLSearchParams();
    if (fonts.length || cjkFont !== undefined) {
      params.set("fonts", JSON.stringify({ fonts, cjkFont }));
    }
    if (options.name !== undefined) {
      params.set("name", options.name);
    }
    if (options.readOnly === true) {
      params.set("readOnly", "true");
    }
    if (options.theme !== undefined) {
      params.set("theme", options.theme);
    }
    if (hooks.length) {
      params.set("hooks", hooks.join(","));
    }
    targetOrigin = hostOrigin;
    const query = params.toString();
    const scriptSrc = new URL(FRAME_SCRIPT, baseHref).href;
    const editorWasm = new URL(EDITOR_WASM, baseHref).href;
    const workerSrc = new URL(FRAME_WORKER, baseHref).href;
    const workerWasm = new URL(WORKER_WASM, baseHref).href;
    frameSrcdoc =
      '<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>ReShiki editor</title></head><body><div id="editor"></div>' +
      `<script type="module" id="reshiki-runtime" src="${escapeAttr(scriptSrc)}" data-editor-wasm="${escapeAttr(editorWasm)}" data-worker="${escapeAttr(workerSrc)}" data-worker-wasm="${escapeAttr(workerWasm)}" data-options="${escapeAttr(query ? `?${query}` : "")}" data-parent="${escapeAttr(hostOrigin)}"></script>` +
      "</body></html>";
  }
  let frame;
  if (!startupError) {
    frame = document.createElement("iframe");
    // A frame on another origin needs these to copy and paste.
    frame.allow = "clipboard-read; clipboard-write";
    frame.title = options.title ?? "ReShiki editor";
    frame.style.cssText = "display: block; width: 100%; height: 100%; border: 0";
    if (frameSrc !== undefined) frame.src = frameSrc;
    else frame.srcdoc = frameSrcdoc;
  }
  const pending = new Map();
  const activeXtbHooks = new Map();
  const activeXtbCalculates = new Set();
  let next = 0;
  const listeners = { change: [], dirty: [], title: [], tab: [], crash: [] };
  let dirty = false;
  let reportedDirty = false;
  let isReady = false;
  let supportsDocuments = false;
  let supportsMarkSaved = false;
  let supportsName = false;
  let supportsProtectUnsaved = false;
  let supportsUndo = false;
  let supportsRedo = false;
  let supportsFocus = false;
  let started;
  let failed = false;
  let crashed = false;
  let crashError;
  let removed = false;
  let frameRemoved = false;
  const warnBeforeUnload = (event) => {
    event.preventDefault();
    event.returnValue = "";
  };
  let saveHook = options.onSave;
  let openHook = options.onOpen;
  const ready = new Promise((resolve, reject) => (started = { resolve, reject }));
  // Calls see a failed start; it is not unhandled when nothing else waits.
  ready.catch(() => {});

  const removeFrame = () => {
    if (frameRemoved) return;
    frameRemoved = true;
    frame?.remove();
  };

  const abortActiveXtbHooks = (reason) => {
    for (const controller of activeXtbHooks.values()) {
      if (!controller.signal.aborted) controller.abort(reason);
    }
    activeXtbHooks.clear();
  };

  const detach = ({ keepDirty = false, reason } = {}) => {
    clearTimeout(timer);
    removeEventListener("message", receive);
    const stopReason = reason ?? new Error("The editor was removed");
    abortActiveXtbHooks(stopReason);
    abortAll(activeXtbCalculates, stopReason);
    saveHook = undefined;
    openHook = undefined;
    xtbProvider = undefined;
    if (!keepDirty) {
      dirty = false;
      reportedDirty = false;
    }
    isReady = false;
    supportsDocuments = false;
    supportsMarkSaved = false;
    supportsName = false;
    supportsProtectUnsaved = false;
    supportsUndo = false;
    supportsRedo = false;
    supportsFocus = false;
    Object.keys(listeners).forEach((kind) => (listeners[kind] = []));
    removeFrame();
  };

  const failStartup = (error) => {
    if (removed || failed || crashed || isReady) return;
    failed = true;
    detach({ reason: error });
    started.reject(error);
  };

  const handleCrash = (message) => {
    if (removed || failed || crashed) return;
    crashed = true;
    crashError = new Error(typeof message === "string" && message ? message : "The editor crashed");
    crashError.name = "ReshikiCrashError";
    const notify = listeners.crash;
    started.reject(crashError);
    pending.forEach(({ reject }) => reject(crashError));
    pending.clear();
    detach({ keepDirty: true, reason: crashError });
    if (dirty) addEventListener("beforeunload", warnBeforeUnload);
    for (const { callback } of notify) {
      if (removed) return;
      try {
        callback(crashError);
      } catch (error) {
        console.error(error);
      }
    }
  };

  // A frame whose page or scripts fail to load never reports, so stop waiting.
  let timer;
  if (startupError) {
    failed = true;
    frameRemoved = true;
    saveHook = undefined;
    openHook = undefined;
    xtbProvider = undefined;
    started.reject(startupError);
  } else {
    timer = setTimeout(
      () => failStartup(new Error("The editor frame did not start")),
      options.timeout ?? 60_000,
    );
    ready.finally(() => clearTimeout(timer)).catch(() => {});
  }

  const emit = (kind, ...args) => {
    for (const { callback } of listeners[kind]) {
      if (removed || failed || crashed) return;
      try {
        callback(...args);
      } catch (error) {
        console.error(error);
      }
    }
  };

  const flushDirty = () => {
    if (removed || failed || crashed || dirty === reportedDirty) return;
    reportedDirty = dirty;
    emit("dirty", dirty);
  };

  const receive = ({ source, origin, data }) => {
    if (
      removed ||
      failed ||
      crashed ||
      !targetOrigin ||
      source !== frame.contentWindow ||
      origin !== targetOrigin
    )
      return;
    if (data?.event === "ready") {
      if (isReady) return;
      const unsupported = [];
      if (options.name !== undefined && data.name !== true) unsupported.push("name");
      if (options.readOnly === true && data.readOnly !== true) unsupported.push("readOnly");
      if (options.theme !== undefined && data.theme !== true) unsupported.push("theme");
      if (saveHook && data.hooks?.save !== true) unsupported.push("onSave");
      if (openHook && data.hooks?.open !== true) unsupported.push("onOpen");
      if (hasXtbRunJob && data.hooks?.xtb !== true) unsupported.push("xtb");
      if (unsupported.length) {
        failStartup(new Error(`The editor frame does not support ${unsupported.join(", ")}`));
        return;
      }
      isReady = true;
      supportsDocuments = data.documents === true;
      supportsMarkSaved = data.markSaved === true;
      supportsName = data.name === true;
      supportsProtectUnsaved = data.protectUnsaved === true;
      supportsUndo = data.undo === true;
      supportsRedo = data.redo === true;
      supportsFocus = data.focus === true;
      started.resolve();
      // A frame without dirty reports, as before #431, stays clean.
      dirty = Boolean(data.dirty);
      flushDirty();
    } else if (data?.event === "dirty") {
      // Keep isDirty() false until ready; the ready snapshot sets initial state.
      if (!isReady) return;
      dirty = Boolean(data.dirty);
      flushDirty();
    } else if (data?.event === "change") {
      if (isReady && typeof data.dirty === "boolean") dirty = data.dirty;
      const detail = changeDetail(data.detail);
      if (detail !== undefined) emit("change", detail);
      else emit("change");
      flushDirty();
    } else if (data?.event === "crash") {
      handleCrash(data.error);
    } else if (data?.event === "error") {
      failStartup(new Error(data.error));
    } else if (data?.event === "title") {
      emit("title", data.title);
    } else if (data?.event === "tab") {
      if (typeof data.id === "string") {
        // Update dirty before tab listeners run so isDirty() matches mount(),
        // while leaving onDirtyChange to follow change/dirty in order.
        if (isReady && typeof data.dirty === "boolean") dirty = data.dirty;
        emit("tab", data.id);
      }
    } else if (data?.event === "fonterror") {
      (options.onError ?? console.error)(new Error(data.error));
    } else if (data?.hook === "save") {
      const hook = saveHook;
      if (!isReady || !hook || typeof data.hookId !== "number") return;
      const { hookId } = data;
      const details = saveDetails(data.details);
      if (typeof data.format !== "string" || !isUint8Array(data.bytes) || !details) {
        frame.contentWindow?.postMessage(
          { hookId, error: "Invalid save hook payload" },
          targetOrigin,
        );
        return;
      }
      const output =
        data.bytes instanceof Uint8Array
          ? data.bytes
          : new Uint8Array(data.bytes.buffer, data.bytes.byteOffset, data.bytes.byteLength);
      (async () => {
        try {
          const saved = await hook(data.format, output, details);
          if (removed || failed || crashed) return;
          if (typeof saved !== "boolean") {
            throw new TypeError("onSave must return a boolean");
          }
          frame.contentWindow?.postMessage({ hookId, result: saved }, targetOrigin);
        } catch (error) {
          if (!removed && !failed && !crashed) {
            frame.contentWindow?.postMessage(
              { hookId, error: String(error?.message ?? error) },
              targetOrigin,
            );
          }
        }
      })();
    } else if (data?.hook === "open") {
      const hook = openHook;
      if (!isReady || !hook || typeof data.hookId !== "number") return;
      const { hookId } = data;
      (async () => {
        try {
          const opened = await hook();
          if (removed || failed || crashed) return;
          const result = opened == null ? null : normalizeOpenResult(opened);
          frame.contentWindow?.postMessage({ hookId, result }, targetOrigin);
        } catch (error) {
          if (!removed && !failed && !crashed) {
            frame.contentWindow?.postMessage(
              { hookId, error: String(error?.message ?? error) },
              targetOrigin,
            );
          }
        }
      })();
    } else if (data?.hook === "xtb") {
      const provider = xtbProvider;
      if (!isReady || !provider || typeof provider.runJob !== "function") return;
      if (typeof data.hookId !== "number" || !Number.isSafeInteger(data.hookId)) return;
      const { hookId } = data;
      if (activeXtbHooks.has(hookId)) {
        frame.contentWindow?.postMessage({ hookId, error: "Duplicate xTB hookId" }, targetOrigin);
        return;
      }
      if (!isUint8Array(data.request)) {
        frame.contentWindow?.postMessage(
          { hookId, error: "Invalid xTB hook payload" },
          targetOrigin,
        );
        return;
      }
      const rawRequest = toUint8Array(data.request);
      if (rawRequest.byteLength > MAX_XTB_REQUEST_BYTES) {
        frame.contentWindow?.postMessage(
          { hookId, error: "xTB request exceeds 4 MiB" },
          targetOrigin,
        );
        return;
      }
      if (activeXtbHooks.size >= MAX_PENDING_XTB_JOBS) {
        frame.contentWindow?.postMessage(
          { hookId, error: "Too many concurrent xTB requests" },
          targetOrigin,
        );
        return;
      }
      const request = toExactUint8Array(rawRequest);
      const controller = new AbortController();
      activeXtbHooks.set(hookId, controller);
      (async () => {
        try {
          const reply = await provider.runJob(request, {
            signal: controller.signal,
          });
          if (removed || failed || crashed || activeXtbHooks.get(hookId) !== controller) return;
          if (!isUint8Array(reply)) {
            throw new TypeError("xtb.runJob must return a Uint8Array");
          }
          const bytes = toUint8Array(reply);
          if (bytes.byteLength > MAX_XTB_REPLY_BYTES) {
            throw new RangeError("xTB response exceeds 64 MiB");
          }
          frame.contentWindow?.postMessage(
            { hookId, result: toExactUint8Array(bytes) },
            targetOrigin,
          );
          if (activeXtbHooks.get(hookId) === controller) activeXtbHooks.delete(hookId);
        } catch (error) {
          if (activeXtbHooks.get(hookId) !== controller) return;
          activeXtbHooks.delete(hookId);
          if (!removed && !failed && !crashed) {
            const message = String(error?.message ?? error);
            const payload =
              typeof error?.name === "string" && error.name && error.name !== "Error"
                ? { hookId, error: message, errorName: error.name }
                : { hookId, error: message };
            try {
              frame.contentWindow?.postMessage(payload, targetOrigin);
            } catch {
              // Best-effort error reply if the frame window cannot receive messages.
            }
          }
        }
      })();
    } else if (data?.hook === "xtb-cancel") {
      if (!isReady || !xtbProvider || typeof xtbProvider.runJob !== "function") return;
      if (typeof data.hookId !== "number" || !Number.isSafeInteger(data.hookId)) return;
      const controller = activeXtbHooks.get(data.hookId);
      if (!controller) return;
      activeXtbHooks.delete(data.hookId);
      controller.abort(abortError("The xTB job was canceled"));
    } else if (pending.has(data?.id)) {
      const { resolve, reject } = pending.get(data.id);
      pending.delete(data.id);
      if ("error" in data) reject(new Error(data.error));
      else resolve(data.result);
    }
  };
  if (!startupError) {
    addEventListener("message", receive);
    element.append(frame);
  }

  const call = async (method, args, requires = {}) => {
    if (removed) throw new Error("The editor was removed");
    if (crashed) throw crashError;
    await ready;
    if (removed) throw new Error("The editor was removed");
    if (crashed) throw crashError;
    if (requires.documents && !supportsDocuments) {
      throw new Error("The editor frame does not support the document API");
    }
    if (requires.markSaved && !supportsMarkSaved) {
      throw new Error("The editor frame does not support markSaved");
    }
    if (requires.name && !supportsName) {
      throw new Error("The editor frame does not support document names");
    }
    if (requires.protectUnsaved && !supportsProtectUnsaved) {
      throw new Error("The editor frame does not support protectUnsaved");
    }
    if (requires.undo && !supportsUndo) {
      throw new Error("The editor frame does not support undo");
    }
    if (requires.redo && !supportsRedo) {
      throw new Error("The editor frame does not support redo");
    }
    if (requires.focus && !supportsFocus) {
      throw new Error("The editor frame does not support focus");
    }
    const target = frame.contentWindow;
    if (!target) throw new Error("The editor frame is not available");
    const id = ++next;
    return new Promise((resolve, reject) => {
      pending.set(id, { resolve, reject });
      target.postMessage({ id, method, args }, targetOrigin);
    });
  };

  const subscribe = (kind, callback) => {
    if (removed || failed || crashed) return () => {};
    const entry = { callback };
    listeners[kind] = [...listeners[kind], entry];
    return () => {
      listeners[kind] = listeners[kind].filter((item) => item !== entry);
    };
  };
  if (options.onChange) subscribe("change", options.onChange);
  if (options.onDirtyChange) subscribe("dirty", options.onDirtyChange);
  if (options.onTitleChange) subscribe("title", options.onTitleChange);
  if (options.onTabChange) subscribe("tab", options.onTabChange);
  if (options.onCrash) subscribe("crash", options.onCrash);

  return {
    ready,
    load: async (data, format = "auto", options) => {
      const { document: target, name, protectUnsaved } = loadOptions(options);
      const protect = protectUnsaved === true;
      if (target === undefined && name === undefined && !protect) {
        return call("load", [data, format]);
      }
      const wire = {};
      if (target !== undefined) wire.document = target;
      if (name !== undefined) wire.name = name;
      if (protect) wire.protectUnsaved = true;
      return call("load", [data, format, wire], {
        documents: target !== undefined,
        name: name !== undefined,
        protectUnsaved: protect,
      });
    },
    save: async (format = "rsk", options) => {
      const target = documentOption(options);
      return target === undefined
        ? call("save", [format])
        : call("save", [format, { document: target }], { documents: true });
    },
    exportImage: async (format = "svg", options) => {
      const target = documentOption(options);
      return target === undefined
        ? call("exportImage", [format])
        : call("exportImage", [format, { document: target }], {
            documents: true,
          });
    },
    calculate: async (options) => {
      const { document: target, providerOptions, signal: calcSignal } = calculateOptions(options);
      if (removed) throw new Error("The editor was removed");
      if (crashed) throw crashError;
      if (!hasXtbCalculate) {
        throw new Error("No xTB provider was configured");
      }
      const { controller, release } = linkAbort(activeXtbCalculates, calcSignal);
      try {
        await raceAbort(ready, controller.signal);
        if (removed) throw new Error("The editor was removed");
        if (crashed) throw crashError;
        throwIfAborted(controller.signal);
        const provider = xtbProvider;
        if (typeof provider?.calculate !== "function") {
          throw new Error("No xTB provider was configured");
        }
        const rsk = await raceAbort(
          target === undefined
            ? call("save", ["rsk"])
            : call("save", ["rsk", { document: target }], { documents: true }),
          controller.signal,
        );
        if (removed) throw new Error("The editor was removed");
        if (crashed) throw crashError;
        throwIfAborted(controller.signal);
        if (typeof rsk !== "string") {
          throw new TypeError("Could not snapshot drawing as rsk");
        }
        if (encoder.encode(rsk).byteLength > MAX_XTB_REQUEST_BYTES) {
          throw new RangeError("xTB request exceeds 4 MiB");
        }
        const result = await raceAbort(
          provider.calculate({ rsk }, { ...providerOptions, signal: controller.signal }),
          controller.signal,
        );
        if (removed) throw new Error("The editor was removed");
        if (crashed) throw crashError;
        throwIfAborted(controller.signal);
        return result;
      } finally {
        release();
      }
    },
    documents: () => call("documents", [], { documents: true }),
    markSaved: async (options) => {
      const { document: target, revision } = markSavedOptions(options);
      const wire = {};
      if (target !== undefined) wire.document = target;
      if (revision !== undefined) wire.revision = revision;
      return Object.keys(wire).length
        ? call("markSaved", [wire], { markSaved: true })
        : call("markSaved", [], { markSaved: true });
    },
    undo: () => call("undo", [], { undo: true }),
    redo: () => call("redo", [], { redo: true }),
    focus: async (options) => {
      const wire = focusOptions(options);
      if (removed) throw new Error("The editor was removed");
      if (crashed) throw crashError;
      await ready;
      if (removed) throw new Error("The editor was removed");
      if (crashed) throw crashError;
      if (!supportsFocus) {
        throw new Error("The editor frame does not support focus");
      }
      if (wire === undefined) frame.focus?.();
      else frame.focus?.(wire);
      return call("focus", wire === undefined ? [] : [wire], { focus: true });
    },
    onChange: (callback) => subscribe("change", callback),
    isDirty: () => dirty,
    onDirtyChange: (callback) => subscribe("dirty", callback),
    onTitleChange: (callback) => subscribe("title", callback),
    onTabChange: (callback) => subscribe("tab", callback),
    onCrash: (callback) => {
      if (crashed && !removed) {
        let subscribed = true;
        queueMicrotask(() => {
          if (removed || !subscribed) return;
          try {
            callback(crashError);
          } catch (error) {
            console.error(error);
          }
        });
        return () => {
          subscribed = false;
        };
      }
      return subscribe("crash", callback);
    },
    destroy() {
      if (removed) return;
      removed = true;
      const error = new Error("The editor was removed");
      removeEventListener("beforeunload", warnBeforeUnload);
      started.reject(error);
      pending.forEach(({ reject }) => reject(error));
      pending.clear();
      detach({ reason: error });
    },
  };
}
