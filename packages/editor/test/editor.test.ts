// mount() lifecycle against a minimal stand-in module: one editor at a time,
// stale handles after destroy, and a crash that traps the instance.
import { expect, mock, test } from "bun:test";

type Gate = { promise: Promise<void>; open: () => void };
const gate = (): Gate => {
  let open = () => {};
  const promise = new Promise<void>((resolve) => (open = resolve));
  return { promise, open };
};

const calls: string[] = [];
let mountGate: Gate | undefined;
let loadGate: Gate | undefined;
const loadArgs: unknown[][] = [];
let freed = 0;
let dirty = false;
let crash: ((message: string) => void) | undefined;
const handlers: Record<string, ((...args: unknown[]) => unknown) | undefined> = {};
const register = (name: string) => (callback?: (...args: unknown[]) => unknown) => {
  handlers[name] = callback;
};
mock.module("../dist/editor/reshiki.js", () => ({
  default: async () => {},
  setWorker() {},
  addFont() {
    calls.push("addFont");
  },
  onCrash(callback: (message: string) => void) {
    crash = callback;
  },
  mount: async () => {
    calls.push("mount");
    await mountGate?.promise;
  },
  load: async (...args: [Uint8Array, string, ...unknown[]]) => {
    calls.push("load");
    loadArgs.push(args.slice(1));
    await loadGate?.promise;
    if (args[1] === "bad") throw new Error("unreadable");
    return {
      warnings: [],
      free() {
        freed += 1;
      },
    };
  },
  save: async () => {
    calls.push("save");
    return new TextEncoder().encode("saved");
  },
  documents: async () => "[]",
  markSaved: async () => {},
  isDirty: () => {
    calls.push("isDirty");
    return dirty;
  },
  onChange: register("change"),
  onDirtyChange: register("dirty"),
  onTitleChange: register("title"),
  onTabChange: register("tab"),
  onSave: register("save"),
  onOpen: register("open"),
  destroy() {
    calls.push("destroy");
  },
}));

const host = () => ({ replaceChildren() {} }) as unknown as HTMLElement;
const unload: unknown[] = [];
Object.assign(globalThis, {
  addEventListener: (type: string, listener: unknown) =>
    type === "beforeunload" && unload.push(listener),
  removeEventListener: (type: string, listener: unknown) => {
    if (type === "beforeunload") unload.splice(unload.indexOf(listener), 1);
  },
});
const options = { cjkFont: false as const };
const { mount } = await import("../src/editor.js?direct");

test("one mount at a time; destroy frees the page and ends stale handles", async () => {
  mountGate = gate();
  const first = mount(host(), options);
  await expect(mount(host(), options)).rejects.toThrow("already mounted");
  mountGate.open();
  const stale = await first;
  await expect(stale.load("C", "bad")).rejects.toThrow("unreadable");
  const seen: boolean[] = [];
  const unsubscribe = stale.onDirtyChange((value) => seen.push(value));
  loadGate = gate();
  const pending = stale.load("C", "smiles");
  stale.destroy();
  await expect(pending).rejects.toThrow("destroyed");
  loadGate.open();
  loadGate = undefined;

  const editor = await mount(host(), options);
  calls.length = 0;
  handlers.dirty?.(true);
  unsubscribe();
  stale.destroy();
  await expect(stale.save()).rejects.toThrow("destroyed");
  expect(stale.isDirty()).toBeFalse();
  expect(stale.onChange(() => {})).toBeFunction();
  expect(seen).toEqual([]);
  expect(calls).toEqual([]);
  expect(await editor.save()).toBe("saved");
  editor.destroy();
});

test("an aborted element reload never reaches or replaces the drawing", async () => {
  const editor = await mount(host(), options);
  loadArgs.length = 0;
  // Public calls keep their arity; the private signal is passed through.
  await editor.load("C", "smiles");
  await editor.load("C", "smiles", { name: "A" });
  const live = new AbortController();
  await editor.load("C", "smiles", undefined, live.signal);
  expect(loadArgs).toEqual([
    ["smiles"],
    ["smiles", undefined, "A"],
    ["smiles", undefined, undefined, live.signal],
  ]);

  const before = new AbortController();
  before.abort(new Error("src removed"));
  await expect(editor.load("C", "smiles", undefined, before.signal)).rejects.toThrow("src removed");
  expect(loadArgs).toHaveLength(3);

  // A module that finishes anyway gives no stale result, and is still freed.
  const during = new AbortController();
  loadGate = gate();
  const pending = editor.load("C", "smiles", undefined, during.signal);
  during.abort(new Error("src changed"));
  const freedBefore = freed;
  loadGate.open();
  loadGate = undefined;
  await expect(pending).rejects.toThrow("src changed");
  expect(freed).toBe(freedBefore + 1);
  editor.destroy();
});

test("a crash rejects calls, keeps the dirty warning until destroy, and blocks remounts", async () => {
  const reports: Error[] = [];
  const editor = await mount(host(), { ...options, onCrash: (error) => reports.push(error) });
  const late = new Promise<Error>((resolve) => editor.onCrash(resolve));
  handlers.dirty?.(true);
  loadGate = gate();
  const pending = editor.load("C", "smiles");
  calls.length = 0;
  crash?.("panicked at layout");
  crash?.("again");
  await expect(pending).rejects.toThrow("Reload the page");
  expect(reports).toHaveLength(1);
  expect(reports[0].name).toBe("ReshikiCrashError");
  expect(await late).toBe(reports[0]);
  const after = await new Promise<Error>((resolve) => editor.onCrash(resolve));
  expect(after).toBe(reports[0]);
  editor.onCrash((error) => reports.push(error))();
  await Promise.resolve();
  expect(reports).toHaveLength(1);
  expect(editor.isDirty()).toBeTrue();
  await expect(editor.save()).rejects.toBe(reports[0]);
  await expect(mount(host(), options)).rejects.toBe(reports[0]);
  expect(unload).toHaveLength(1);
  editor.onCrash((error) => reports.push(error));
  editor.destroy();
  await Promise.resolve();
  expect(unload).toHaveLength(0);
  expect(editor.isDirty()).toBeFalse();
  expect(calls).toEqual([]);
  expect(reports).toHaveLength(1);
});

test("a crash while fonts load rejects the mount once", async () => {
  const fresh = await import("../src/editor.js?crash-while-mounting");
  const fetched = globalThis.fetch;
  globalThis.fetch = (() => new Promise(() => {})) as unknown as typeof fetch;
  try {
    const reports: Error[] = [];
    const mounting = fresh.mount(host(), {
      ...options,
      fonts: ["https://example.test/stalled.ttf"],
      onCrash: (error) => reports.push(error),
    });
    const previous = crash;
    while (crash === previous) await Promise.resolve();
    calls.length = 0;
    crash?.("fatal runner error");
    await expect(mounting).rejects.toThrow("fatal runner error");
    expect(reports).toHaveLength(1);
    expect(calls).toEqual([]);
  } finally {
    globalThis.fetch = fetched;
  }
});
