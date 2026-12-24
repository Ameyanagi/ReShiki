// Shared structural validation and cancellation helpers for optional host xTB
// providers (such as `createXtb()` from `@ameyanagi/reshiki-headless/xtb/browser`).
// No xTB engine or package dependency lives here.

const XTB_METHODS = new Set(["gfn2", "gfnff", "gxtb"]);

export const MAX_PENDING_XTB_JOBS = 8;
export const MAX_XTB_REQUEST_BYTES = 4 * 1024 * 1024;
export const MAX_XTB_REPLY_BYTES = 64 * 1024 * 1024;
export const MAX_XTB_STEPS = 999;
export const SET_XTB = Symbol.for("reshiki.setXtb");

export const isUint8Array = (value) =>
  value instanceof Uint8Array ||
  (ArrayBuffer.isView(value) && Object.prototype.toString.call(value) === "[object Uint8Array]");

export const toUint8Array = (value) =>
  value instanceof Uint8Array
    ? value
    : new Uint8Array(value.buffer, value.byteOffset, value.byteLength);

export const toExactUint8Array = (bytes) =>
  bytes.constructor === Uint8Array &&
  bytes.byteOffset === 0 &&
  bytes.byteLength === bytes.buffer.byteLength
    ? bytes
    : new Uint8Array(bytes);

export const abortError = (message = "The operation was aborted") => {
  const error = new Error(message);
  error.name = "AbortError";
  return error;
};

const isAbortSignal = (value) =>
  typeof value === "object" &&
  value !== null &&
  typeof value.aborted === "boolean" &&
  typeof value.addEventListener === "function";

export const throwIfAborted = (signal) => {
  if (!signal?.aborted) return;
  if (typeof signal.throwIfAborted === "function") signal.throwIfAborted();
  throw signal.reason ?? abortError();
};

export const abortWith = (controller, reason) => {
  if (controller.signal.aborted) return;
  if (reason !== undefined) controller.abort(reason);
  else controller.abort();
};

export const abortAll = (active, reason) => {
  for (const controller of active) abortWith(controller, reason);
  active.clear();
};

export const linkAbort = (active, signal) => {
  throwIfAborted(signal);
  const controller = new AbortController();
  const onAbort = () => abortWith(controller, signal?.reason);
  active.add(controller);
  signal?.addEventListener?.("abort", onAbort, { once: true });
  return {
    controller,
    release() {
      signal?.removeEventListener?.("abort", onAbort);
      active.delete(controller);
    },
  };
};

export const raceAbort = (promise, signal) => {
  if (!signal) return promise;
  if (signal.aborted) {
    Promise.resolve(promise).catch(() => {});
    return Promise.reject(signal.reason ?? abortError());
  }
  return new Promise((resolve, reject) => {
    const onAbort = () => {
      Promise.resolve(promise).catch(() => {});
      reject(signal.reason ?? abortError());
    };
    signal.addEventListener("abort", onAbort, { once: true });
    Promise.resolve(promise).then(
      (value) => {
        signal.removeEventListener("abort", onAbort);
        resolve(value);
      },
      (error) => {
        signal.removeEventListener("abort", onAbort);
        reject(error);
      },
    );
  });
};

export const validateXtb = (xtb, { allowNull = false } = {}) => {
  if (xtb === undefined || (allowNull && xtb === null)) return undefined;
  if (typeof xtb !== "object" || xtb === null) {
    throw new TypeError("xtb must be an object");
  }
  if (xtb.runJob !== undefined && typeof xtb.runJob !== "function") {
    throw new TypeError("xtb.runJob must be a function");
  }
  if (xtb.calculate !== undefined && typeof xtb.calculate !== "function") {
    throw new TypeError("xtb.calculate must be a function");
  }
  if (typeof xtb.runJob !== "function" && typeof xtb.calculate !== "function") {
    throw new TypeError("xtb must provide runJob or calculate");
  }
  return xtb;
};

export const calculateOptions = (options) => {
  if (options === undefined) {
    return { document: undefined, providerOptions: {}, signal: undefined };
  }
  if (typeof options !== "object" || options === null) {
    throw new TypeError("options must be an object");
  }
  const { document, method, optimize, frequencies, hessian, signal, maxSteps } = options;
  if (document !== undefined && typeof document !== "string") {
    throw new TypeError("document must be a string");
  }
  if (method !== undefined && !XTB_METHODS.has(method)) {
    throw new TypeError('method must be "gfn2", "gfnff", or "gxtb"');
  }
  if (optimize !== undefined && typeof optimize !== "boolean") {
    throw new TypeError("optimize must be a boolean");
  }
  if (frequencies !== undefined && typeof frequencies !== "boolean") {
    throw new TypeError("frequencies must be a boolean");
  }
  if (hessian !== undefined && hessian !== "analytic") {
    throw new TypeError('hessian must be "analytic"');
  }
  if (hessian === "analytic" && frequencies === false) {
    throw new TypeError("hessian cannot be combined with frequencies: false");
  }
  if (signal !== undefined && !isAbortSignal(signal)) {
    throw new TypeError("signal must be an AbortSignal");
  }
  if (maxSteps !== undefined) {
    if (optimize !== true) {
      throw new TypeError("maxSteps requires geometry optimization");
    }
    if (typeof maxSteps !== "number" || !Number.isInteger(maxSteps)) {
      throw new TypeError("maxSteps must be an integer between 1 and 999");
    }
    if (maxSteps < 1 || maxSteps > MAX_XTB_STEPS) {
      throw new RangeError("maxSteps must be an integer between 1 and 999");
    }
  }
  const providerOptions = {};
  if (method !== undefined) providerOptions.method = method;
  if (optimize !== undefined) providerOptions.optimize = optimize;
  if (frequencies !== undefined) providerOptions.frequencies = frequencies;
  if (hessian !== undefined) providerOptions.hessian = hessian;
  if (maxSteps !== undefined) providerOptions.maxSteps = maxSteps;
  return { document, providerOptions, signal };
};
