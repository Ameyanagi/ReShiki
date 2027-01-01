// Only failures before an operation is posted may fall back to the caller.
// A timed-out operation must never run twice.
const failed = (message) => Object.assign(new Error(message), { code: "failed" });
// The calling thread; workers are numbered from 1 as they start.
const DIRECT = 0;

export function createFigureWorker({
  module,
  direct,
  fonts,
  createWorker,
  available = () => typeof Worker === "function",
  loadTimeout = 60_000,
  jobTimeout = 60_000,
  queueTimeout = 60_000,
  maxPending = 8,
  // Background jobs wait this long after the last job ends, a background one
  // included, so a drag's frames never queue behind one.
  idleDelay = 300,
}) {
  let worker;
  let generation = DIRECT;
  let ready;
  let active;
  let sentFonts = 0;
  let next = 0;
  let pumping = false;
  let running;
  let lastJob = 0;
  let resume;
  // Whether the event loop has turned since the last job: input and other
  // timers run between two jobs on the calling thread.
  let rested = false;
  const queue = [];
  // Background jobs run only once no job has ended for `idleDelay`.
  const idle = [];

  // State kept by one backend (a scene) is reachable only there.
  const stale = (pin) => pin !== undefined && pin !== DIRECT && (!worker || pin !== generation);
  const lost = () =>
    Object.assign(new Error("The rendering worker holding this restarted; open it again"), {
      code: "invalid_arguments",
      lost: true,
    });

  const stop = () => {
    if (worker) {
      worker.onmessage = worker.onerror = worker.onmessageerror = null;
      worker.terminate();
    }
    worker = ready = undefined;
    sentFonts = 0;
    // Calls queued for the stopped worker's scenes hear so now, not when
    // their queue wait ends.
    for (const jobs of [queue, idle]) {
      for (const job of jobs.filter((job) => stale(job.pin))) {
        jobs.splice(jobs.indexOf(job), 1);
        clearTimeout(job.wait);
        job.reject(lost());
      }
    }
  };

  const start = () => {
    if (ready) return ready;
    ready = new Promise((resolve, reject) => {
      let loaded = false;
      const timer = setTimeout(
        () => reject(failed("The rendering worker did not load in time")),
        loadTimeout,
      );
      const startupFailed = (message) => {
        clearTimeout(timer);
        reject(failed(message));
      };
      try {
        generation += 1;
        worker = createWorker();
        // Node-compatible hosts may offer Worker too; an idle renderer need
        // not keep their process alive. Browsers have no unref method.
        worker.unref?.();
        worker.onmessage = ({ data }) => {
          if (!loaded) {
            if (data?.type === "ready") {
              loaded = true;
              clearTimeout(timer);
              resolve();
            } else
              startupFailed(data?.error?.message ?? "The rendering worker could not initialize");
            return;
          }
          if (!active || data?.id !== active.id) {
            active?.reject(failed("The rendering worker returned an unexpected response"));
            return;
          }
          if (data.type === "result" || data.type === "error") {
            sentFonts = data.fonts;
            if (data.type === "result") active.resolve(data.value);
            else {
              const error = new Error(data.error?.message ?? "Rendering failed");
              error.code = data.error?.code ?? "failed";
              active.reject(error, data.fatal === true);
            }
          } else active.reject(failed("The rendering worker returned an unexpected response"));
        };
        const broken = (event) => {
          event.preventDefault?.();
          const error = failed(event.message || "The rendering worker stopped");
          if (loaded) {
            if (active) active.reject(error);
            else stop();
          } else startupFailed(error.message);
        };
        worker.onerror = worker.onmessageerror = broken;
        worker.postMessage({ type: "init", module: module() });
      } catch (error) {
        startupFailed(`Could not start the rendering worker: ${error?.message ?? error}`);
      }
    });
    return ready;
  };

  const pump = async () => {
    if (pumping) return;
    pumping = true;
    try {
      while (queue.length || idle.length) {
        const quiet = lastJob + idleDelay - Date.now();
        if (!queue.length && (quiet > 0 || !rested)) {
          clearTimeout(resume);
          resume = setTimeout(
            () => {
              rested = true;
              void pump();
            },
            Math.max(quiet, 0),
          );
          break;
        }
        rested = false;
        const job = (running = queue.shift() ?? idle.shift());
        job.start?.();
        clearTimeout(job.wait);
        if (job.pin === DIRECT || !available()) {
          try {
            job.resolve(await direct(job.operation, job.args), DIRECT);
          } catch (error) {
            job.reject(error);
          }
          continue;
        }
        try {
          await start();
        } catch {
          // Nothing was dispatched: retain compatibility with hosts that
          // cannot start module workers (including restrictive CSPs).
          stop();
          try {
            job.resolve(await direct(job.operation, job.args), DIRECT);
          } catch (error) {
            job.reject(error);
          }
          continue;
        }
        try {
          const value = await new Promise((resolve, reject) => {
            const timer = setTimeout(
              () => active?.reject(failed("Rendering reached its time limit")),
              jobTimeout,
            );
            active = {
              id: job.id,
              resolve(value) {
                clearTimeout(timer);
                active = undefined;
                resolve(value);
              },
              reject(error, transport = true) {
                clearTimeout(timer);
                active = undefined;
                if (transport) stop();
                reject(error);
              },
            };
            try {
              worker.postMessage({
                type: "run",
                id: job.id,
                operation: job.operation,
                args: job.args,
                fonts: fonts.slice(sentFonts, job.fonts),
              });
            } catch (error) {
              // An argument that cannot be cloned was never sent: only this
              // call is wrong, and the worker keeps its scenes.
              if (error?.name === "DataCloneError")
                active.reject(
                  Object.assign(new Error(`An argument cannot be sent: ${error.message}`), {
                    code: "invalid_arguments",
                  }),
                  false,
                );
              else
                active.reject(
                  failed(`Could not reach the rendering worker: ${error?.message ?? error}`),
                );
            }
          });
          job.resolve(value, generation);
        } catch (error) {
          job.reject(error);
        }
      }
    } finally {
      pumping = false;
      running = undefined;
    }
  };

  return {
    /** `pin` runs the job only on that backend; `report` resolves
     * `[value, backend]` to pin later jobs with. A `background` job waits,
     * without a time limit or a place in the queue, until no other job does.
     * Aborting `signal` drops a job while it waits, and `start` hears when it
     * leaves the queue. A `reserved` job, such as freeing a scene, always
     * gets a place in the queue and waits there as long as it takes. */
    run(
      operation,
      args,
      { pin, report = false, background = false, reserved = false, signal, start } = {},
    ) {
      if (stale(pin)) return Promise.reject(lost());
      const busy = pumping && !running?.background;
      if (!background && !reserved && queue.length + Number(busy) >= maxPending) {
        return Promise.reject(failed("The rendering queue is full"));
      }
      // Queued jobs own their input. postMessage never transfers caller memory.
      const owned = args.map((arg) => (arg instanceof Uint8Array ? new Uint8Array(arg) : arg));
      return new Promise((resolve, reject) => {
        const job = {
          id: ++next,
          operation,
          args: owned,
          fonts: fonts.length,
          pin,
          background,
          start,
          // With `report`, the value comes with the backend that made it.
          resolve: (value, backend) => {
            settle();
            resolve(report ? [value, backend] : value);
          },
          reject: (error) => {
            settle();
            reject(error);
          },
        };
        const abort = () => {
          const jobs = background ? idle : queue;
          const index = jobs.indexOf(job);
          if (index >= 0) {
            jobs.splice(index, 1);
            clearTimeout(job.wait);
            reject(signal.reason);
          }
        };
        const settle = () => {
          lastJob = Date.now();
          rested = false;
          signal?.removeEventListener("abort", abort);
        };
        signal?.addEventListener("abort", abort, { once: true });
        if (background) {
          idle.push(job);
          void pump();
          return;
        }
        if (!reserved)
          job.wait = setTimeout(() => {
            const index = queue.indexOf(job);
            if (index >= 0) {
              queue.splice(index, 1);
              signal?.removeEventListener("abort", abort);
              reject(failed("Rendering waited too long in the queue"));
            }
          }, queueTimeout);
        queue.push(job);
        void pump();
      });
    },
  };
}
