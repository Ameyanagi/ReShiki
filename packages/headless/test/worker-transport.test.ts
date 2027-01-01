// No generated module is imported: these exercise the public wrapper and real
// transport/handler with isolated stand-ins, even before a Wasm build.
import { expect, test } from "bun:test";
import { createApi, PLAYING } from "../src/api.js";
import { createFigureWorker } from "../src/figure-worker.js";
import { createWorkerHandler } from "../src/worker-handler.js";
import type { SceneView } from "../src/index.js";

const encoder = new TextEncoder();
const decoder = new TextDecoder();
const pause = (ms = 0) => new Promise((resolve) => setTimeout(resolve, ms));
const coded = (message: string, code = "invalid_arguments") =>
  Object.assign(new Error(message), { code });

function setup(options: Record<string, unknown> = {}, failedStarts = 0) {
  const workers: any[] = [];
  const modules: unknown[] = [];
  const direct: unknown[] = [];
  const initialized: unknown[] = [];
  const freed: string[] = [];
  const views: string[] = [];
  // Each path scene call in order, and the progress its builds report.
  const calls: string[] = [];
  const progress: { remaining: number; nearer: boolean }[] = [];
  // How far each build looked past the frame drawn last, how many samples it
  // kept, and when it ran.
  const aheads: number[] = [];
  const keeps: number[] = [];
  const builtAt: number[] = [];
  // Called while a build or a render runs, to act in the middle of one.
  const hooks: { onBuild?: () => void; onRender?: () => void } = {};
  const module = { customCompiledModule: true };
  let operation: ((name: string, args: unknown[], fonts: number[]) => unknown) | undefined;
  const wasmFor = (main = false) => {
    const fonts: number[] = [];
    const invoke = async (name: string, ...args: unknown[]) => {
      if (main) direct.push([name, args]);
      if (!main && operation) return operation(name, args, fonts);
      if (args[1] === "bad") throw coded("Unknown input format bad");
      const result = JSON.stringify({ name, args: [...(args[0] as Uint8Array)], fonts });
      return name === "renderSvg" ? result : encoder.encode(result);
    };
    return {
      workerModule: () => module,
      addFont(bytes: Uint8Array) {
        if (!bytes[0]) throw coded("Not a TrueType or OpenType font", "failed");
        fonts.push(bytes[0]);
        return 1;
      },
      convert: (...args: unknown[]) => invoke("convert", ...args),
      renderSvg: (...args: unknown[]) => invoke("renderSvg", ...args),
      renderPng: (...args: unknown[]) => invoke("renderPng", ...args),
      read: async (data: Uint8Array) => ({
        drawing: decoder.decode(data),
        warnings: ["import"],
        free: () => freed.push("read"),
      }),
      smiles: (data: Uint8Array) => decoder.decode(data),
      inchi: (data: Uint8Array) => "InChI=" + decoder.decode(data),
      predictNmr: (_: Uint8Array, format: string, nucleus: string) =>
        JSON.stringify({ format, nucleus }),
      openOrbitals(xyz: Uint8Array, data: Uint8Array, reference?: number) {
        return this.openScene(
          encoder.encode(`${decoder.decode(xyz)}:${decoder.decode(data)}:${reference ?? 0}`),
        );
      },
      renderEsp: (density: Uint8Array, potential: Uint8Array, options: string) => {
        const { iso, rangeEhPerE, mesh } = JSON.parse(options);
        if (main) direct.push(["renderEsp", [density, potential, options]]);
        return JSON.stringify({
          svg: [decoder.decode(density), decoder.decode(potential)].join(" + "),
          mesh: mesh ? { iso, rangeEhPerE } : undefined,
        });
      },
      // A scene draws the text it was opened from.
      openScene(data: Uint8Array) {
        const text = decoder.decode(data);
        const kind = text.startsWith("path") ? "path" : "single";
        return {
          info: () => JSON.stringify({ text, kind }),
          png: (view: string, size: number) => {
            views.push(view);
            return encoder.encode(text + ":" + size);
          },
          show: (shown: string) => {
            if (shown.includes("bad")) throw coded("No such orbital");
            calls.push(`show ${text}`);
          },
          render: (view: string) => {
            views.push(view);
            calls.push(`render ${text}`);
            hooks.onRender?.();
            return text;
          },
          build: (ahead: number, keep: number) => {
            calls.push(`build ${text}`);
            aheads.push(ahead);
            keeps.push(keep);
            builtAt.push(Date.now());
            hooks.onBuild?.();
            return JSON.stringify(progress.shift() ?? { remaining: 0, nearer: false });
          },
          free: () => freed.push(text),
        };
      },
    };
  };
  class FakeWorker {
    onmessage: any;
    onerror: any;
    onmessageerror: any;
    terminated = false;
    messages: any[] = [];
    receive = createWorkerHandler(
      async (input: any) => {
        modules.push(input.module_or_path);
      },
      wasmFor(),
      (data: any) => {
        queueMicrotask(() => {
          if (!this.terminated) this.onmessage?.({ data: structuredClone(data) });
        });
      },
    );
    postMessage(message: unknown) {
      const data = structuredClone(message);
      this.messages.push(data);
      queueMicrotask(() => {
        if (!this.terminated) void this.receive({ data });
      });
    }
    terminate() {
      this.terminated = true;
    }
  }
  const api = createApi({
    load: async (input: unknown) => {
      initialized.push(input);
    },
    wasm: wasmFor(true),
    createWorker: () => {
      if (failedStarts-- > 0) throw new Error("CSP");
      const worker = new FakeWorker();
      workers.push(worker);
      return worker;
    },
    workerOptions: { available: () => true, ...options },
  });
  return {
    api,
    workers,
    modules,
    module,
    direct,
    initialized,
    freed,
    views,
    calls,
    progress,
    aheads,
    keeps,
    builtAt,
    hooks,
    setOperation: (value: typeof operation) => {
      operation = value;
    },
  };
}

test("ESP passes both cubes and options through the rendering worker and fallback", async () => {
  const worker = setup();
  const direct = setup({ available: () => false });
  const potential = encoder.encode("ESP samples");
  const scale = { iso: 0.003, rangeEhPerE: 0.025 };
  const render = (fixture: ReturnType<typeof setup>) =>
    fixture.api.renderEsp("density samples", potential, { ...scale, mesh: true });
  const output = await render(worker);
  expect(output).toEqual({ svg: "density samples + ESP samples", mesh: scale });
  expect(await render(direct)).toEqual(output);
  expect(potential.byteLength).toBe(11);
  expect(worker.direct).toHaveLength(0);
  expect(direct.direct).toHaveLength(1);
});

test("custom init inputs are passed unchanged; failed loads retry and workers get the compiled module", async () => {
  const module = new WebAssembly.Module(new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0]));
  for (const input of [
    undefined,
    "custom.wasm",
    new URL("https://example.test/custom.wasm"),
    new Request("https://example.test/custom.wasm"),
    new Response(new Uint8Array([1])),
    new Uint8Array([1]),
    new ArrayBuffer(1),
    module,
  ]) {
    const calls: unknown[] = [];
    const api = createApi({
      load: async (value: unknown) => {
        calls.push(value);
        if (calls.length === 1) throw new Error("load failed");
      },
      wasm: {},
      createWorker: () => {
        throw new Error("unused");
      },
    });
    await expect(api.init(input)).rejects.toThrow("load failed");
    await api.init(input);
    await api.init();
    expect(calls).toHaveLength(2);
    expect(input === undefined ? calls[1] : (calls[1] as any).module_or_path).toBe(input);
  }
  const run = setup();
  await run.api.init(new Response("custom bytes"));
  expect(run.workers).toHaveLength(0);
  await run.api.renderSvg("CC", "smiles");
  expect(run.modules).toEqual([run.module]);
  expect(run.initialized).toHaveLength(1);
  expect(run.direct).toHaveLength(0);
});

test("accepted fonts replay in order, caller buffers stay intact, and SVG/binary output types stay unchanged", async () => {
  const run = setup();
  const font = new Uint8Array([1]);
  expect(await run.api.addFont(font)).toBe(1);
  font[0] = 99;
  await expect(run.api.addFont(new Uint8Array([0]))).rejects.toMatchObject({ code: "failed" });
  const data = new Uint8Array([7, 8]);
  const first = await run.api.renderPng(data, "rsk", { maxWidth: 40, maxHeight: 30 });
  expect(first).toBeInstanceOf(Uint8Array);
  expect(JSON.parse(decoder.decode(first))).toMatchObject({ args: [7, 8], fonts: [1] });
  expect([...data]).toEqual([7, 8]);
  expect(data.byteLength).toBe(2);
  await run.api.addFont(new Uint8Array([2]));
  expect(JSON.parse(await run.api.renderSvg(data, "rsk"))).toMatchObject({ fonts: [1, 2] });
  for (const format of ["svg", "pdf", "cdxml", "cdx"]) {
    const output = await run.api.convert(data, "rsk", format);
    expect(typeof output === "string").toBe(format === "svg" || format === "cdxml");
  }
  expect(run.workers).toHaveLength(1);
  expect(
    run.workers[0].messages.filter((m: any) => m.type === "run").map((m: any) => m.fonts.length),
  ).toEqual([1, 1, 0, 0, 0, 0]);
});

test("operation failures retain error.code and reuse the worker without executing directly", async () => {
  const run = setup();
  await expect(run.api.renderPng("CC", "bad")).rejects.toMatchObject({
    message: "Unknown input format bad",
    code: "invalid_arguments",
  });
  await run.api.renderPng("CC", "smiles");
  expect(run.workers).toHaveLength(1);
  expect(run.direct).toHaveLength(0);
});

test("concurrent calls are serialized and queued input is owned", async () => {
  const run = setup();
  let release: (() => void) | undefined;
  const started: number[] = [];
  run.setOperation(async (_name, args) => {
    started.push((args[0] as Uint8Array)[0]);
    if (started.length === 1)
      await new Promise<void>((resolve) => {
        release = resolve;
      });
    return new Uint8Array([started.at(-1)!]);
  });
  await run.api.init();
  const first = run.api.renderPng(new Uint8Array([1]), "rsk");
  await pause();
  const input = new Uint8Array([2]);
  const second = run.api.renderPng(input, "rsk");
  await pause();
  input[0] = 3;
  expect(started).toEqual([1]);
  release!();
  await Promise.all([first, second]);
  expect(started).toEqual([1, 2]);
});

test("no Worker and startup-only failures fall back before any operation is dispatched", async () => {
  const noWorker = setup({ available: () => false });
  await noWorker.api.renderSvg("CC", "smiles");
  expect(noWorker.workers).toHaveLength(0);
  expect(noWorker.direct).toHaveLength(1);
  for (const mode of ["constructor", "init", "timeout"]) {
    let direct = 0;
    let dispatched = 0;
    let terminated = false;
    const client = createFigureWorker({
      module: () => ({}),
      fonts: [],
      available: () => true,
      loadTimeout: 5,
      direct: () => {
        direct += 1;
        return "fallback";
      },
      createWorker: () => {
        if (mode === "constructor") throw new Error("CSP");
        const worker: any = {
          terminate() {
            terminated = true;
          },
          postMessage(data: any) {
            if (data.type === "run") dispatched += 1;
            else if (mode === "init")
              queueMicrotask(() =>
                worker.onmessage({
                  data: { type: "startup-error", error: { message: "init failed" } },
                }),
              );
          },
        };
        return worker;
      },
    });
    expect(await client.run("renderSvg", [new Uint8Array([1])])).toBe("fallback");
    expect(direct).toBe(1);
    expect(dispatched).toBe(0);
    if (mode !== "constructor") expect(terminated).toBeTrue();
  }
});

test("a timed-out dispatched job rejects once, restarts, and replays fonts without a direct retry", async () => {
  const run = setup({ jobTimeout: 5 });
  await run.api.addFont(new Uint8Array([4]));
  run.setOperation(() => new Promise(() => {}));
  await expect(run.api.renderPng("CC", "smiles")).rejects.toMatchObject({
    code: "failed",
    message: "Rendering reached its time limit",
  });
  expect(run.workers[0].terminated).toBeTrue();
  run.setOperation(undefined);
  const result = JSON.parse(await run.api.renderSvg("CC", "smiles"));
  expect(result.fonts).toEqual([4]);
  expect(run.workers).toHaveLength(2);
  expect(run.direct).toHaveLength(0);
});

test("a Wasm trap retires the worker and its scenes without replaying the failed call", async () => {
  const run = setup();
  const scene = await run.api.openScene("A", "rsk");
  run.setOperation(() => {
    throw new WebAssembly.RuntimeError("unreachable");
  });
  await expect(run.api.renderPng("CC", "smiles")).rejects.toMatchObject({
    code: "failed",
    message: "unreachable",
  });
  expect(run.workers[0].terminated).toBeTrue();
  await expect(scene.render()).rejects.toThrow("restarted");
  run.setOperation(undefined);
  expect(await run.api.smiles("CO", "smiles")).toBe("CO");
  expect(run.workers).toHaveLength(2);
  expect(run.direct).toHaveLength(0);
});

test("transport errors terminate the active worker and the next request starts another", async () => {
  const run = setup();
  run.setOperation(() => new Promise(() => {}));
  const result = run.api.renderPng("CC", "smiles");
  await pause();
  run.workers[0].onmessageerror({ message: "clone failed" });
  await expect(result).rejects.toMatchObject({ code: "failed", message: "clone failed" });
  expect(run.workers[0].terminated).toBeTrue();
  run.setOperation(undefined);
  await run.api.renderSvg("CC", "smiles");
  expect(run.workers).toHaveLength(2);
  expect(run.direct).toHaveLength(0);
});

test("pending count and queue wait are bounded", async () => {
  const run = setup({ maxPending: 2, queueTimeout: 5, jobTimeout: 1000 });
  let release: (() => void) | undefined;
  run.setOperation(async () => {
    await new Promise<void>((resolve) => {
      release = resolve;
    });
    return new Uint8Array([1]);
  });
  const first = run.api.renderPng("CC", "smiles");
  await pause();
  const second = run.api.renderPng("CC", "smiles");
  await expect(run.api.renderPng("CC", "smiles")).rejects.toThrow("queue is full");
  await expect(second).rejects.toThrow("waited too long");
  release!();
  await first;
});

test("a scene opened before a worker restart never reaches a scene opened after it", async () => {
  const run = setup({ jobTimeout: 5 });
  const a = await run.api.openScene("A");
  run.setOperation(() => new Promise(() => {}));
  await expect(run.api.renderPng("CC", "smiles")).rejects.toThrow("time limit");
  run.setOperation(undefined);
  const b = await run.api.openScene("B");
  expect(run.workers).toHaveLength(2);
  await expect(a.render()).rejects.toMatchObject({
    code: "invalid_arguments",
    message: expect.stringContaining("open it again"),
  });
  await a.close();
  expect(await b.render()).toBe("B");
  expect(run.freed).toEqual([]);
});

test("a scene's close waits in a full queue, never turned away, and is shared while in flight", async () => {
  const run = setup({ maxPending: 1, queueTimeout: 5, jobTimeout: 1000 });
  const scene = await run.api.openScene("A");
  let release: (() => void) | undefined;
  run.setOperation(
    () =>
      new Promise((resolve) => {
        release = () => resolve(new Uint8Array([1]));
      }),
  );
  const busy = run.api.renderPng("CC", "smiles");
  await pause();
  await expect(run.api.renderPng("CC", "smiles")).rejects.toThrow("queue is full");
  const closing = scene.close();
  expect(scene.close()).toBe(closing);
  // Closed for every other call from the first close on.
  await expect(scene.render()).rejects.toThrow("This scene is closed");
  // Longer than the queue's time limit: a close is never dropped from it.
  await pause(20);
  expect(run.freed).toEqual([]);
  release!();
  await busy;
  run.setOperation(undefined);
  await closing;
  expect(run.freed).toEqual(["A"]);
});

test("a scene opened on the calling thread stays there once a worker starts", async () => {
  const run = setup({}, 1);
  const scene = await run.api.openScene("A");
  expect(run.workers).toHaveLength(0);
  await run.api.renderSvg("CC", "smiles");
  expect(run.workers).toHaveLength(1);
  expect(await scene.render()).toBe("A");
  await scene.close();
  expect(run.freed).toEqual(["A"]);
});

test("a stale scene hears that its worker restarted even when the queue is full", async () => {
  const run = setup({ maxPending: 1, jobTimeout: 5 });
  const scene = await run.api.openScene("A");
  run.setOperation(() => new Promise(() => {}));
  await expect(run.api.renderPng("CC", "smiles")).rejects.toThrow("time limit");
  let release: (() => void) | undefined;
  run.setOperation(
    () =>
      new Promise((resolve) => {
        release = () => resolve(new Uint8Array([1]));
      }),
  );
  const busy = run.api.renderPng("CC", "smiles");
  await pause();
  expect(run.workers).toHaveLength(2);
  await expect(scene.render()).rejects.toMatchObject({
    code: "invalid_arguments",
    message: expect.stringContaining("restarted"),
  });
  await scene.close();
  release!();
  await busy;
});

test("queued scene calls hear that their worker restarted before their queue wait ends", async () => {
  const run = setup({ jobTimeout: 30, queueTimeout: 50 });
  const scene = await run.api.openScene("A");
  run.setOperation(() => new Promise(() => {}));
  const stopping = run.api.renderPng("CC", "smiles");
  await pause();
  // This one takes the replacement worker and holds it past the scene calls' wait.
  const holding = run.api.renderPng("CC", "smiles");
  await pause();
  const [render, close, first, second] = await Promise.allSettled([
    scene.render(),
    scene.close(),
    stopping,
    holding,
  ]);
  expect(render).toMatchObject({
    status: "rejected",
    reason: { code: "invalid_arguments", message: expect.stringContaining("restarted") },
  });
  expect(close.status).toBe("fulfilled");
  expect(first).toMatchObject({ reason: { message: "Rendering reached its time limit" } });
  expect(second).toMatchObject({ reason: { message: "Rendering reached its time limit" } });
});

test("a bad idPrefix rejects only its own call; the worker and its scenes stay", async () => {
  const run = setup();
  const scene = await run.api.openScene("A");
  const bad: unknown[] = [Symbol("fig"), 7, "1fig", "a b", "x".repeat(65)];
  for (const idPrefix of bad) {
    await expect(
      run.api.renderSvg("CC", "smiles", { idPrefix } as { idPrefix: string }),
    ).rejects.toMatchObject({ code: "invalid_arguments" });
    await expect(scene.render({ idPrefix } as SceneView)).rejects.toMatchObject({
      code: "invalid_arguments",
    });
  }
  // Nor does any other argument the worker cannot receive.
  await expect(
    run.api.renderSvg("CC", "smiles", { theme: Symbol("dark") } as unknown as { theme: "dark" }),
  ).rejects.toMatchObject({ code: "invalid_arguments" });
  expect(run.workers).toHaveLength(1);
  expect(run.workers[0].terminated).toBeFalse();
  expect(await scene.render()).toBe("A");
});

test("a scene's render sends its own idPrefix whatever the view serializes to", async () => {
  const run = setup();
  const scene = await run.api.openScene("A");
  class View {
    rotation = [1, 0, 0, 0];
    idPrefix = "fig";
    toJSON() {
      return {};
    }
  }
  await scene.render(new View() as SceneView);
  expect(JSON.parse(run.views[0])).toEqual({ rotation: [1, 0, 0, 0], idPrefix: "fig" });
});

test("default ID prefixes carry at least 10 random characters", async () => {
  const run = setup();
  const scene = await run.api.openScene("A");
  await scene.render();
  await scene.render();
  const [a, b] = run.views.map((view) => JSON.parse(view).idPrefix);
  expect(a).toMatch(/^r[0-9a-z]{11,}$/);
  expect(a.slice(0, -1)).toBe(b.slice(0, -1));
  expect(a).not.toBe(b);
});

test("the API loads and draws with a given prefix where there is no global crypto", async () => {
  const saved = Object.getOwnPropertyDescriptor(globalThis, "crypto")!;
  Object.defineProperty(globalThis, "crypto", {
    configurable: true,
    get() {
      throw new ReferenceError("crypto is not defined");
    },
  });
  try {
    const run = setup();
    const svg = await run.api.renderSvg("CC", "smiles", { idPrefix: "fig" });
    expect(JSON.parse(svg).name).toBe("renderSvg");
  } finally {
    Object.defineProperty(globalThis, "crypto", saved);
  }
});

test("a scene's render refuses unknown view keys and names the allowed ones", async () => {
  const run = setup();
  const scene = await run.api.openScene("A");
  await expect(scene.render({ quailty: "turning" } as unknown as SceneView)).rejects.toMatchObject({
    code: "invalid_arguments",
    message: expect.stringContaining("rotation, theme, background, quality, idPrefix"),
  });
  expect(run.views).toEqual([]);
});

/** Wait until the path scene's background builds stop. */
async function settled(calls: string[]) {
  for (let seen = -1; seen !== calls.length;) {
    seen = calls.length;
    await pause(5);
  }
}

test("a path builds its samples one job at a time, only while no other job waits", async () => {
  const run = setup({ maxPending: 2, idleDelay: 0 });
  run.progress.push(
    { remaining: 2, nearer: true },
    { remaining: 1, nearer: false },
    { remaining: 0, nearer: true },
  );
  const scene = await run.api.openScene("path");
  let built = 0;
  scene.addEventListener("built", () => (built += 1));
  // Calls made while a build runs go next, and the build leaves them room.
  let renders: Promise<unknown> | undefined;
  run.hooks.onBuild = () => {
    run.hooks.onBuild = undefined;
    renders = Promise.all([scene.render({ frame: "R" }), scene.render({ frame: 3 })]);
  };
  await scene.showOrbital("HOMO");
  await settled(run.calls);
  await renders;
  await settled(run.calls);
  expect(run.calls).toEqual([
    "show path",
    "build path",
    "render path",
    "render path",
    "build path",
    "build path",
  ]);
  expect(built).toBe(2);
  expect(run.views.map((view) => JSON.parse(view).frame)).toEqual(["R", 3]);
  // Each later call checks for samples left to build.
  await scene.render();
  await settled(run.calls);
  expect(run.calls.slice(-2)).toEqual(["render path", "build path"]);
  await scene.close();
});

test("a path's builds wait until the worker has been quiet for a while", async () => {
  const run = setup({ idleDelay: 40 });
  run.progress.push({ remaining: 1, nearer: true }, { remaining: 0, nearer: false });
  const scene = await run.api.openScene("path");
  await scene.showOrbital("HOMO");
  // A drag: each frame comes soon after the last.
  for (let i = 0; i < 4; i++) {
    await scene.render({ frame: i });
    await pause(10);
  }
  expect(run.calls).not.toContain("build path");
  await pause(150);
  expect(run.calls.filter((call) => call === "build path")).toHaveLength(2);
  await scene.close();
});

test("a background build waits for the quiet time after a long job ends", async () => {
  const run = setup({ idleDelay: 40 });
  let doneAt = 0;
  run.setOperation(async () => {
    await pause(80);
    doneAt = Date.now();
    return encoder.encode("slow");
  });
  const scene = await run.api.openScene("path");
  await scene.showOrbital("HOMO");
  await run.api.renderPng("C", "smiles");
  await settled(run.calls);
  await pause(60);
  expect(run.builtAt).toHaveLength(1);
  expect(run.builtAt[0] - doneAt).toBeGreaterThanOrEqual(35);
  await scene.close();
});

test("a single geometry builds nothing in the background, and a closed path stops", async () => {
  const run = setup({ idleDelay: 0 });
  const single = await run.api.openScene("single");
  await single.showOrbital("HOMO");
  await single.render();
  await settled(run.calls);
  expect(run.calls).toEqual(["show single", "render single"]);
  // A build still waiting when the path closes never runs or speaks.
  const quiet = setup({ idleDelay: 20 });
  quiet.progress.push({ remaining: 5, nearer: true });
  const path = await quiet.api.openScene("path");
  let built = 0;
  path.addEventListener("built", () => (built += 1));
  await path.showOrbital("HOMO");
  await path.close();
  await settled(quiet.calls);
  await pause(40);
  expect(quiet.calls).toEqual(["show path"]);
  expect(quiet.workers[0].messages.map((message: any) => message.operation)).not.toContain(
    "buildScene",
  );
  expect(built).toBe(0);
});

test("a build begun before a new selection or a close says nothing", async () => {
  const run = setup({ idleDelay: 0 });
  run.progress.push({ remaining: 1, nearer: true }, { remaining: 0, nearer: true });
  const scene = await run.api.openScene("path");
  let built = 0;
  scene.addEventListener("built", () => (built += 1));
  // The first build is running when the selection changes.
  let changed: Promise<void> | undefined;
  run.hooks.onBuild = () => {
    run.hooks.onBuild = undefined;
    changed = scene.showOrbital("LUMO");
  };
  await scene.showOrbital("HOMO");
  await settled(run.calls);
  await changed;
  await settled(run.calls);
  expect(run.calls).toEqual(["show path", "build path", "show path", "build path"]);
  expect(built).toBe(1);
  run.progress.push({ remaining: 0, nearer: true });
  await scene.render();
  const closed = scene.close();
  await settled(run.calls);
  await closed;
  expect(built).toBe(1);
});

test("without a worker a path builds only the sample of the frame drawn last", async () => {
  const run = setup({ idleDelay: 0 }, 1);
  run.progress.push({ remaining: 3, nearer: true });
  const scene = await run.api.openScene("path");
  await scene.showOrbital("HOMO");
  await scene.render({ frame: 3 });
  await settled(run.calls);
  expect(run.workers).toHaveLength(0);
  expect(run.aheads.length).toBeGreaterThan(0);
  expect(run.aheads.every((ahead) => ahead === 0)).toBe(true);
  const worker = setup({ idleDelay: 0 });
  const path = await worker.api.openScene("path");
  await path.showOrbital("HOMO");
  await settled(worker.calls);
  expect(worker.aheads).toEqual([2]);
  expect(worker.keeps).toEqual([2]);
});

test("a played path builds each frame's sample between frames, then the rest", async () => {
  const run = setup({ idleDelay: 300 });
  run.progress.push({ remaining: 1, nearer: true }, { remaining: 0, nearer: true });
  const scene = await run.api.openScene("path");
  let built = 0;
  scene.addEventListener("built", () => (built += 1));
  await scene.showOrbital("HOMO");
  await settled(run.calls);
  // Before playback, the neighbours' build waits for a quiet worker.
  expect(run.calls).toEqual(["show path"]);
  // A frame drawn during a build goes next; the following build does not
  // wait for a quiet worker.
  let frame: Promise<unknown> | undefined;
  run.hooks.onBuild = () => {
    run.hooks.onBuild = undefined;
    frame = scene.render({ frame: 2 });
  };
  scene[PLAYING](true);
  await settled(run.calls);
  await frame;
  await settled(run.calls);
  // The last build looks again at the frame drawn during the first.
  expect(run.calls).toEqual(["show path", "build path", "render path", "build path", "build path"]);
  // Each frame's own sample only, keeping every sample built.
  expect(run.aheads).toEqual([0, 0, 0]);
  expect(run.keeps).toEqual([30, 30, 30]);
  expect(built).toBe(2);
  // Paused, it builds the rest of the path once the worker is quiet again.
  scene[PLAYING](false);
  await scene.render({ frame: 3 });
  await pause(20);
  expect(run.calls.slice(-1)).toEqual(["render path"]);
  await pause(400);
  expect(run.calls.slice(-1)).toEqual(["build path"]);
  expect([run.aheads.at(-1), run.keeps.at(-1)]).toEqual([30, 30]);
  await scene.close();
});

test("a closed playing path drops its queued build", async () => {
  const run = setup({ idleDelay: 300 });
  run.progress.push({ remaining: 1, nearer: true });
  const scene = await run.api.openScene("path");
  await scene.showOrbital("HOMO");
  // A frame drawn during the first build runs before the next build, and the
  // scene closes while it renders.
  let frame: Promise<unknown> | undefined;
  let closed: Promise<void> | undefined;
  run.hooks.onBuild = () => {
    run.hooks.onBuild = undefined;
    frame = scene.render({ frame: 2 }).catch(() => {});
  };
  run.hooks.onRender = () => {
    run.hooks.onRender = undefined;
    closed = scene.close();
  };
  scene[PLAYING](true);
  await settled(run.calls);
  await frame;
  await closed;
  expect(run.calls).toEqual(["show path", "build path", "render path"]);
});

test("an orbital change refused during a build leaves that build's news", async () => {
  const run = setup({ idleDelay: 0 });
  run.progress.push({ remaining: 0, nearer: true });
  const scene = await run.api.openScene("path");
  let built = 0;
  scene.addEventListener("built", () => (built += 1));
  let refused: Promise<void> | undefined;
  run.hooks.onBuild = () => {
    run.hooks.onBuild = undefined;
    refused = scene.showOrbital("bad");
  };
  await scene.showOrbital("HOMO");
  await settled(run.calls);
  await expect(refused).rejects.toMatchObject({ code: "invalid_arguments" });
  await settled(run.calls);
  expect(built).toBe(1);
});

test("a frame drawn while a build runs is looked at again once it settles", async () => {
  const run = setup({ idleDelay: 0 });
  // The running build sees nothing left; the far frame drawn meanwhile does.
  run.progress.push({ remaining: 0, nearer: false }, { remaining: 0, nearer: true });
  const scene = await run.api.openScene("path");
  let built = 0;
  scene.addEventListener("built", () => (built += 1));
  let meanwhile: Promise<unknown> | undefined;
  run.hooks.onBuild = () => {
    run.hooks.onBuild = undefined;
    meanwhile = Promise.allSettled([scene.render({ frame: 100 }), scene.showOrbital("bad")]);
  };
  await scene.showOrbital("HOMO");
  await settled(run.calls);
  await meanwhile;
  await settled(run.calls);
  expect(run.calls.filter((call) => call === "build path")).toHaveLength(2);
  expect(built).toBe(1);
});

test("every background build waits for the quiet time, after another build too", async () => {
  const run = setup({ idleDelay: 40 });
  run.progress.push({ remaining: 1, nearer: false }, { remaining: 0, nearer: false });
  const scene = await run.api.openScene("path");
  await scene.showOrbital("HOMO");
  await pause(200);
  expect(run.builtAt).toHaveLength(2);
  expect(run.builtAt[1] - run.builtAt[0]).toBeGreaterThanOrEqual(35);
  // Without a worker, two paths' builds take turns too.
  const direct = setup({ idleDelay: 30 }, 2);
  direct.progress.push({ remaining: 0, nearer: false }, { remaining: 0, nearer: false });
  const paths = [await direct.api.openScene("path"), await direct.api.openScene("path")];
  await Promise.all(paths.map((path) => path.showOrbital("HOMO")));
  await pause(150);
  expect(direct.workers).toHaveLength(0);
  expect(direct.builtAt).toHaveLength(2);
  expect(direct.builtAt[1] - direct.builtAt[0]).toBeGreaterThanOrEqual(25);
});

test("background jobs leave no abort listener behind", async () => {
  const listeners = new Set<unknown>();
  const signal = {
    addEventListener: (_: string, listener: unknown) => listeners.add(listener),
    removeEventListener: (_: string, listener: unknown) => listeners.delete(listener),
  };
  const renderer = createFigureWorker({
    module: () => ({}),
    direct: async () => 1,
    fonts: [],
    createWorker: () => {
      throw new Error("unused");
    },
    available: () => false,
    idleDelay: 0,
  });
  for (let i = 0; i < 25; i++) {
    await renderer.run("buildScene", [1], { pin: 0, background: true, signal });
  }
  expect(listeners.size).toBe(0);
});

test("queued jobs leave no abort listener behind, timed out or run", async () => {
  const listeners = new Set<unknown>();
  const signal = {
    addEventListener: (_: string, listener: unknown) => listeners.add(listener),
    removeEventListener: (_: string, listener: unknown) => listeners.delete(listener),
  };
  let release: (() => void) | undefined;
  const renderer = createFigureWorker({
    module: () => ({}),
    direct: (operation: string) =>
      operation === "slow" ? new Promise<number>((resolve) => (release = () => resolve(1))) : 1,
    fonts: [],
    createWorker: () => {
      throw new Error("unused");
    },
    available: () => false,
    queueTimeout: 50,
  });
  const slow = renderer.run("slow", [], { pin: 0, signal });
  while (!release) await pause();
  const waiting = [1, 2, 3].map(() => renderer.run("buildScene", [1], { pin: 0, signal }));
  const outcomes = await Promise.allSettled(waiting);
  expect(outcomes.map((outcome) => outcome.status)).toEqual(["rejected", "rejected", "rejected"]);
  release!();
  await slow;
  expect(listeners.size).toBe(0);
});

test("a frame that is not an index or a named frame is refused before it is sent", async () => {
  const run = setup();
  for (const text of ["path", "single"]) {
    const scene = await run.api.openScene(text);
    for (const frame of [Number.NaN, Infinity, -Infinity, -1, 1.5, "ts", null]) {
      await expect(scene.render({ frame } as unknown as SceneView)).rejects.toMatchObject({
        code: "invalid_arguments",
      });
    }
  }
  expect(run.views).toEqual([]);
});

test("raw orbital scenes use their original backend for both image formats and disposal", async () => {
  for (const available of [true, false]) {
    const run = setup({ available: () => available });
    const xyz = encoder.encode("XYZ");
    const results = [{ energy: -1 }, { energy: -2 }];
    const scene = await run.api.openOrbitals(xyz, results, { reference: 1 });
    const label = 'XYZ:[{"energy":-1},{"energy":-2}]:1';
    expect(xyz.byteLength).toBe(3);
    await scene.showOrbital("HOMO");
    expect(await scene.render()).toBe(label);
    const png = await scene.renderPng({ size: 1200, theme: "dark", frame: 1 });
    expect(png).toBeInstanceOf(Uint8Array);
    expect(decoder.decode(png)).toBe(label + ":1200");
    expect(JSON.parse(run.views[1])).toMatchObject({ theme: "dark", frame: 1 });
    expect(decoder.decode(await scene.renderPng())).toBe(label + ":1024");
    for (const size of [0, -1, 1.1, NaN, Infinity, 4001]) {
      await expect(scene.renderPng({ size })).rejects.toMatchObject({ code: "invalid_arguments" });
      await expect(scene.render({ size })).rejects.toMatchObject({ code: "invalid_arguments" });
    }
    await scene.close();
    expect(run.freed).toEqual([label]);
    await expect(scene.renderPng()).rejects.toMatchObject({ code: "invalid_arguments" });
    for (const reference of [-1, 1.25, 2 ** 32]) {
      await expect(run.api.openOrbitals(xyz, "{}", { reference })).rejects.toMatchObject({
        code: "invalid_arguments",
      });
    }
    const second = await run.api.openOrbitals("X", encoder.encode("{}"));
    expect(await second.render()).toBe("X:{}:0");
    await second.close();
    expect(run.workers.length).toBe(Number(available));
  }
});

test("invalid raw orbital inputs fail before dispatch", async () => {
  const run = setup();
  const loop: any = {};
  loop.self = loop;
  for (const data of [undefined, { a: 1n }, loop, () => {}]) {
    await expect(run.api.openOrbitals("XYZ", data)).rejects.toMatchObject({
      code: "invalid_arguments",
    });
  }
  await expect(run.api.openOrbitals("XYZ", {}, null)).rejects.toMatchObject({
    code: "invalid_arguments",
  });
  await expect(run.api.openOrbitals(undefined, {})).rejects.toMatchObject({
    code: "invalid_arguments",
  });
  expect(run.workers).toHaveLength(0);
});

test("raw paths retain scrubbed frames and avoid idle direct builds", async () => {
  for (const available of [true, false]) {
    const run = setup({ available: () => available, idleDelay: 0 });
    const scene = await run.api.openOrbitals("path", [{}, {}]);
    await scene.render({ frame: 1 });
    await pause(15);
    expect(run.keeps).toEqual(available ? [8] : []);
    expect(run.aheads).toEqual(available ? [2] : []);
    await scene.close();
  }
});

test("chemistry batches observe the same pending limit on either backend", async () => {
  for (const available of [true, false]) {
    const run = setup({ available: () => available });
    const results = await Promise.allSettled(
      Array.from({ length: 9 }, () => run.api.smiles("CO", "smiles")),
    );
    expect(results.filter((r) => r.status === "fulfilled")).toHaveLength(8);
    expect(results[8]).toMatchObject({ status: "rejected", reason: { code: "failed" } });
    expect(await run.api.smiles("CO", "smiles")).toBe("CO");
  }
});

test("structure reads, text conversion and chemistry share the worker queue", async () => {
  for (const available of [true, false]) {
    const run = setup({ available: () => available });
    expect(await run.api.read("CO", "smiles")).toEqual({ drawing: "CO", warnings: ["import"] });
    expect(run.freed).toEqual(["read"]);
    expect(await run.api.smiles("CO", "smiles")).toBe("CO");
    expect(await run.api.inchi("CO", "smiles")).toBe("InChI=CO");
    expect(await run.api.predictNmr("CO", "smiles", "1H")).toEqual({
      format: "smiles",
      nucleus: "1H",
    });
    expect(typeof (await run.api.convert("CO", "smiles", "rsk"))).toBe("string");
    if (available) {
      expect(
        run.workers[0].messages.filter((m: any) => m.type === "run").map((m: any) => m.operation),
      ).toEqual(["read", "smiles", "inchi", "predictNmr", "convert"]);
    } else expect(run.workers.length).toBe(0);
  }
});
