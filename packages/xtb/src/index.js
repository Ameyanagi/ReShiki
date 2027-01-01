// The browser engine is a separate, replaceable WebAssembly module. Neither
// importing this file nor creating a provider loads the numerical code.
const MAX_BODY = 4 * 1024 * 1024;
const abort = () => new DOMException("The xTB calculation was canceled", "AbortError");

/** Link to the engine notices, corresponding source and replacement instructions. */
export const xtbNoticesUrl = new URL("./NOTICE.txt", import.meta.url).href;

/** URLs a service worker can precache for an unbundled installation. */
export function xtbAssets() {
  // Keep bundlers from emitting raw copies alongside the compiled worker.
  const files = ["./worker.js", "./reshiki_xtb_web.js", "./reshiki_xtb_web_bg.wasm"];
  return [import.meta.url, ...files.map((file) => new URL(file, import.meta.url).href)];
}

// A single owner controls the lifetime of the engine and its allocation
// budget. Only framed sessions survive a successful request.
function channel(workerUrl, timeoutMs) {
  let worker;
  let pending;
  let closed = false;

  function close(reason = abort()) {
    if (closed) return;
    closed = true;
    worker?.terminate();
    worker = undefined;
    pending?.(reason);
  }

  async function send(operation, bytes, signal) {
    if (closed) throw new Error("The xTB session has closed");
    if (pending) throw new Error("An xTB request is already running");
    if (signal?.aborted) {
      close();
      throw signal.reason ?? abort();
    }
    if (
      !ArrayBuffer.isView(bytes) ||
      Object.prototype.toString.call(bytes) !== "[object Uint8Array]"
    ) {
      throw new TypeError("Expected xTB request bytes");
    }
    if (bytes.byteLength > MAX_BODY + (operation === "exchange" ? 16 : 0)) {
      throw new RangeError("The xTB request exceeds 4 MiB");
    }
    worker ??= workerUrl
      ? new Worker(workerUrl, { type: "module", name: "ReShiki xTB" })
      : new Worker(new URL("./worker.js", import.meta.url), {
          type: "module",
          name: "ReShiki xTB",
        });

    const cancel = () => close(signal.reason ?? abort());
    const timer = setTimeout(
      () => close(new DOMException("The xTB calculation timed out", "TimeoutError")),
      timeoutMs,
    );
    try {
      return await new Promise((resolve, reject) => {
        pending = reject;
        signal?.addEventListener("abort", cancel, { once: true });
        worker.onmessage = ({ data }) => {
          if (data.error !== undefined) {
            close(new Error(data.error));
            return;
          }
          resolve(data.value);
          if (data.closed) close();
        };
        worker.onerror = (error) => {
          error.preventDefault();
          close(new Error(error.message || "The xTB worker failed to start"));
        };
        worker.onmessageerror = () => close(new Error("Cannot read the xTB worker reply"));
        // The caller still owns the input and may need it for a retry.
        const input = new Uint8Array(bytes);
        worker.postMessage({ operation, input }, [input.buffer]);
      });
    } catch (error) {
      close();
      throw error;
    } finally {
      pending = undefined;
      clearTimeout(timer);
      signal?.removeEventListener("abort", cancel);
      if (worker) worker.onmessage = null;
      if (operation !== "exchange") close();
    }
  }

  return {
    send,
    close,
    get closed() {
      return closed;
    },
  };
}

/** Create a provider for editor mounting or standalone molecular calculations. */
export function createXtb({ timeoutMs = 120000, workerUrl } = {}) {
  if (!Number.isInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 2147483647) {
    throw new RangeError("Set a positive timeout in milliseconds");
  }

  async function calculate(input, options = {}) {
    const { signal, hessian, ...settings } = options;
    if (signal?.aborted) throw signal.reason ?? abort();
    if (hessian !== undefined) {
      if (hessian !== "analytic") throw new TypeError("Browser xTB supports analytic Hessians");
      if (settings.frequencies === false) {
        throw new TypeError("hessian cannot be combined with frequencies: false");
      }
      settings.frequencies = true;
    }
    if (settings.maxSteps !== undefined) {
      if (settings.optimize !== true)
        throw new TypeError("maxSteps requires geometry optimization");
      if (
        !Number.isInteger(settings.maxSteps) ||
        settings.maxSteps < 1 ||
        settings.maxSteps > 999
      ) {
        throw new RangeError("maxSteps must be an integer from 1 to 999");
      }
    }
    if (typeof input === "string" && input.length > 8192) {
      throw new RangeError("SMILES input exceeds 8192 characters");
    }
    if (typeof input?.rsk === "string" && input.rsk.length > MAX_BODY) {
      throw new RangeError("The xTB request exceeds 4 MiB");
    }
    const bytes = new TextEncoder().encode(JSON.stringify({ ...settings, input }));
    const response = await channel(workerUrl, timeoutMs).send("calculate", bytes, signal);
    return JSON.parse(new TextDecoder().decode(response));
  }

  return {
    calculate,
    optimize(input, options) {
      return calculate(input, { ...options, optimize: true });
    },
    runJob(request, { signal } = {}) {
      return channel(workerUrl, timeoutMs).send("job", request, signal);
    },
    openSession() {
      const session = channel(workerUrl, timeoutMs);
      return {
        exchange: (frame, { signal } = {}) => session.send("exchange", frame, signal),
        close: () => session.close(),
        get closed() {
          return session.closed;
        },
      };
    },
  };
}
