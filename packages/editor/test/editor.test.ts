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
const mountArgs: unknown[][] = [];
const loadArgs: unknown[][] = [];
let undoError: Error | undefined;
let redoError: Error | undefined;
let hostControlsVersionValue: number | undefined = 1;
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
  mount: async (...args: unknown[]) => {
    calls.push("mount");
    mountArgs.push(args);
    await mountGate?.promise;
    (args[0] as { addMountedCanvas?: () => void } | undefined)?.addMountedCanvas?.();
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
  undo: async () => {
    calls.push("undo");
    if (undoError) throw undoError;
  },
  redo: async () => {
    calls.push("redo");
    if (redoError) throw redoError;
  },
  hostControlsVersion: () => hostControlsVersionValue,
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

test("mount readOnly/theme, protected load, undo/redo and canvas focus validate and forward cleanly", async () => {
  // Invalid mount options reject before wasm.mount.
  mountArgs.length = 0;
  await expect(
    mount(host(), { ...options, readOnly: "yes" as unknown as boolean }),
  ).rejects.toThrow(TypeError);
  await expect(mount(host(), { ...options, theme: "sepia" as unknown as "dark" })).rejects.toThrow(
    TypeError,
  );
  expect(mountArgs).toEqual([]);

  // Pre-existing decoy canvas is ignored; focus() targets the mounted canvas.
  const focused: unknown[][] = [];
  const makeCanvas = (label: string) => ({
    label,
    isConnected: true,
    focus(...args: unknown[]) {
      focused.push([label, ...args]);
    },
  });
  const decoy = makeCanvas("decoy");
  const canvases = [decoy];
  const domHost = {
    addMountedCanvas() {
      canvases.push(makeCanvas("mounted"));
    },
    querySelectorAll(selector: string) {
      return selector === "canvas" ? [...canvases] : [];
    },
    contains(node: unknown) {
      return canvases.includes(node as ReturnType<typeof makeCanvas>);
    },
    replaceChildren() {
      canvases.length = 0;
    },
  } as unknown as HTMLElement;

  const editor = await mount(domHost, {
    ...options,
    name: "view.rsk",
    readOnly: true,
    theme: "dark",
  });
  expect(mountArgs.at(-1)?.slice(5)).toEqual(["view.rsk", true, "dark"]);
  expect(mountArgs.at(-1)).toHaveLength(8);

  // focus() targets mounted canvas and forwards validated FocusOptions.
  await editor.focus();
  await editor.focus({ preventScroll: true });
  expect(focused).toEqual([["mounted"], ["mounted", { preventScroll: true }]]);
  await expect(editor.focus(null as unknown as FocusOptions)).rejects.toThrow(TypeError);
  await expect(editor.focus({ preventScroll: "yes" as unknown as boolean })).rejects.toThrow(
    TypeError,
  );

  // protectUnsaved validates and forwards after signal; omission keeps prior arity.
  loadArgs.length = 0;
  await editor.load("C", "smiles", { protectUnsaved: true });
  await editor.load("CC", "smiles", { document: "tab-1", name: "a.smi", protectUnsaved: true });
  await editor.load("CCC", "smiles", { protectUnsaved: false });
  expect(loadArgs).toEqual([
    ["smiles", undefined, undefined, undefined, true],
    ["smiles", "tab-1", "a.smi", undefined, true],
    ["smiles", undefined, undefined, undefined, false],
  ]);
  await expect(
    editor.load("C", "smiles", { protectUnsaved: 1 as unknown as boolean }),
  ).rejects.toThrow(TypeError);

  // undo/redo delegate to wasm and surface read-only errors.
  calls.length = 0;
  await editor.undo();
  await editor.redo();
  expect(calls).toEqual(["undo", "redo"]);
  undoError = new Error("Read-only mode");
  redoError = new Error("Read-only mode");
  await expect(editor.undo()).rejects.toThrow("Read-only mode");
  await expect(editor.redo()).rejects.toThrow("Read-only mode");
  undoError = undefined;
  redoError = undefined;

  editor.destroy();
  await expect(editor.undo()).rejects.toThrow("destroyed");
  await expect(editor.redo()).rejects.toThrow("destroyed");
  await expect(editor.focus()).rejects.toThrow("destroyed");

  // Omitting theme keeps 7-arg readOnly arity; missing canvas rejects focus().
  const plain = await mount(host(), { ...options, readOnly: false });
  expect(mountArgs.at(-1)?.slice(5)).toEqual([undefined, false]);
  expect(mountArgs.at(-1)).toHaveLength(7);
  await expect(plain.focus()).rejects.toThrow("canvas is not available");
  plain.destroy();
});

test("legacy wasm glue without hostControlsVersion fails closed on readOnly/theme/protectUnsaved/undo/redo while keeping ordinary calls working", async () => {
  hostControlsVersionValue = undefined;
  mountArgs.length = 0;
  loadArgs.length = 0;
  try {
    await expect(mount(host(), { ...options, readOnly: true })).rejects.toThrow(
      "does not support readOnly",
    );
    await expect(mount(host(), { ...options, theme: "dark" })).rejects.toThrow(
      "does not support theme",
    );
    expect(mountArgs).toEqual([]);

    // Ordinary mount (and explicit readOnly: false) still work with legacy arity.
    const editor = await mount(host(), { ...options, readOnly: false });
    expect(mountArgs.at(-1)).toHaveLength(5);
    await editor.load("CCO", "smiles");
    await editor.load("CC", "smiles", { protectUnsaved: false });
    expect(loadArgs).toEqual([["smiles"], ["smiles"]]);
    expect(await editor.save()).toBe("saved");

    await expect(editor.load("C", "smiles", { protectUnsaved: true })).rejects.toThrow(
      "does not support protectUnsaved",
    );
    await expect(editor.undo()).rejects.toThrow("does not support undo");
    await expect(editor.redo()).rejects.toThrow("does not support redo");
    expect(loadArgs).toHaveLength(2);
    editor.destroy();
  } finally {
    hostControlsVersionValue = 1;
  }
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
