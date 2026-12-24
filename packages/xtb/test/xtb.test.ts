import { afterEach, beforeEach, expect, test } from "bun:test";
import { createXtb, xtbAssets, xtbNoticesUrl } from "../src/index.js";

const original = globalThis.Worker;
const workers: Probe[] = [];

class Probe {
  request!: { operation: string; input: Uint8Array };
  stopped = false;
  onmessage?: (event: { data: unknown }) => void;
  onerror?: (event: { message: string; preventDefault(): void }) => void;

  constructor(
    public url: URL | string,
    public options: WorkerOptions,
  ) {
    workers.push(this);
  }
  postMessage(request: Probe["request"], transfer: ArrayBuffer[]) {
    this.request = structuredClone(request, { transfer });
  }
  terminate() {
    this.stopped = true;
  }
  reply(value: Uint8Array, closed = false) {
    this.onmessage?.({ data: { value, closed } });
  }
}

beforeEach(() => {
  workers.length = 0;
  globalThis.Worker = Probe as unknown as typeof Worker;
});
afterEach(() => {
  globalThis.Worker = original;
});

test("lazy worker, advertised assets and a single optimization request", async () => {
  const xtb = createXtb();
  expect(workers).toHaveLength(0);
  const result = xtb.optimize("CCO", { hessian: "analytic", maxSteps: 5 });
  const [worker] = workers;
  expect(worker.options.type).toBe("module");
  expect(xtbAssets()).toContain(String(worker.url));
  expect(xtbNoticesUrl).toBe(new URL("NOTICE.txt", worker.url).href);
  expect(worker.request.operation).toBe("calculate");
  expect(JSON.parse(new TextDecoder().decode(worker.request.input))).toEqual({
    input: "CCO",
    frequencies: true,
    maxSteps: 5,
    optimize: true,
  });
  worker.reply(new TextEncoder().encode('{"energy":-1}'));
  expect((await result).energy).toBe(-1);
  expect(worker.stopped).toBe(true);
});

test("sessions serialize exchanges, preserve caller buffers and terminate independently", async () => {
  const xtb = createXtb({ workerUrl: "/my-worker.js" });
  const a = xtb.openSession();
  const b = xtb.openSession();
  const frame = Buffer.from([0, 7, 8, 0]).subarray(1, 3);
  const first = a.exchange(frame);
  const second = b.exchange(frame);
  await expect(a.exchange(frame)).rejects.toThrow("already running");
  expect([...frame]).toEqual([7, 8]);
  expect(workers[0].request.input.buffer.byteLength).toBe(2);
  expect(workers[0].url).toBe("/my-worker.js");
  a.close();
  await expect(first).rejects.toMatchObject({ name: "AbortError" });
  expect(workers[0].stopped).toBe(true);
  expect(workers[1].stopped).toBe(false);
  workers[1].reply(Uint8Array.of(1));
  expect(await second).toEqual(Uint8Array.of(1));
  const last = b.exchange(frame);
  workers[1].reply(Uint8Array.of(2), true);
  expect(await last).toEqual(Uint8Array.of(2));
  expect(b.closed && workers[1].stopped).toBe(true);
  await expect(b.exchange(frame)).rejects.toThrow("closed");
  expect(workers).toHaveLength(2);
});

test("validate sizes and abort before startup, including the 16-byte v3 header", async () => {
  const xtb = createXtb();
  const session = xtb.openSession();
  const limit = 4 * 1024 * 1024;
  await expect(xtb.calculate("O", { signal: AbortSignal.abort() })).rejects.toMatchObject({
    name: "AbortError",
  });
  await expect(xtb.runJob(new Uint8Array(limit + 1))).rejects.toThrow("4 MiB");
  await expect(xtb.calculate("O", { hessian: "analytic", frequencies: false })).rejects.toThrow(
    "frequencies: false",
  );
  await expect(xtb.calculate("O", { maxSteps: 5 })).rejects.toThrow(
    "requires geometry optimization",
  );
  for (const maxSteps of [0, 1.5, NaN, 1000]) {
    await expect(xtb.calculate("O", { optimize: true, maxSteps })).rejects.toThrow("1 to 999");
  }
  await expect(session.exchange(new Uint8Array(limit + 17))).rejects.toThrow("4 MiB");
  expect(workers).toHaveLength(0);
  const pending = session.exchange(new Uint8Array(limit + 16));
  workers[0].reply(Uint8Array.of(3), true);
  await pending;
});

test("cancel, timeout and crash all release the worker and allow a fresh request", async () => {
  const xtb = createXtb({ timeoutMs: 25 });
  const controller = new AbortController();
  const canceled = xtb.runJob(Uint8Array.of(1), { signal: controller.signal });
  controller.abort();
  await expect(canceled).rejects.toMatchObject({ name: "AbortError" });
  await expect(xtb.calculate("O")).rejects.toMatchObject({ name: "TimeoutError" });
  const failed = xtb.calculate("N");
  workers[2].onerror?.({ message: "startup failed", preventDefault() {} });
  await expect(failed).rejects.toThrow("startup failed");
  const next = xtb.runJob(Uint8Array.of(2));
  workers[3].reply(Uint8Array.of(9));
  expect(await next).toEqual(Uint8Array.of(9));
  expect(workers.every((worker) => worker.stopped)).toBe(true);
});
