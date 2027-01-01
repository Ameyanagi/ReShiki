// The editor's loader and <reshiki-editor> with a stand-in for the editor
// wasm, which these tests never start, and just enough of a page.
import { expect, mock, test } from "bun:test";

let loads = 0;
let mounts = 0;
let freed = 0;
let destroyed = 0;
let dirty = false;
const warnings = ["First import warning", "Second import warning"];
const imported: {
  data: Uint8Array;
  format: string;
  document?: string;
  name?: string;
  signal?: AbortSignal;
  protectUnsaved?: boolean;
  argCount: number;
}[] = [];
const savedCalls: { format: string; document?: string; argCount: number }[] = [];
const markSavedCalls: { document?: string; revision?: string; argCount: number }[] = [];
const started: {
  data?: Uint8Array;
  format: string;
  name?: string;
  readOnly?: boolean;
  theme?: string;
  argCount: number;
}[] = [];
let undoCalls = 0;
let redoCalls = 0;
let readOnlyActive = false;
let activeTab = "tab-1";
const tabs = new Map<string, { title: string; dirty: boolean; content: string; revision: string }>([
  ["tab-1", { title: "First", dirty: false, content: "CCO", revision: "rev-1" }],
  ["tab-2", { title: "Second", dirty: true, content: "c1ccccc1", revision: "rev-2" }],
]);
let loadGate: ((signal?: AbortSignal) => Promise<void>) | undefined;
let mountGate: (() => Promise<void>) | undefined;
let onSaveRegistrations = 0;
let onOpenRegistrations = 0;
const setXtbCalls: (((req: Uint8Array, signal: AbortSignal) => Promise<Uint8Array>) | undefined)[] =
  [];
const wasmCallbacks: {
  change?: (detail?: { source: "user" | "host"; revision: string; document: string }) => void;
  dirty?: (value: boolean) => void;
  title?: (value: string) => void;
  tab?: (id: string) => void;
  crash?: (message: string) => void;
  save?: (
    format: string,
    bytes: Uint8Array,
    details: { saveAs: boolean; name: string; document: string; revision: string },
  ) => Promise<boolean>;
  open?: () => Promise<null | { data: Uint8Array; format: string; name?: string }>;
  xtb?: (request: Uint8Array, signal: AbortSignal) => Promise<Uint8Array>;
} = {};
const encoder = new TextEncoder();
mock.module("../dist/editor/reshiki.js", () => ({
  default: async () => {
    loads += 1;
    if (loads === 1) throw new Error("network error");
  },
  mount: async (
    ...args: [
      unknown,
      Uint8Array | undefined,
      string,
      unknown?,
      boolean?,
      string?,
      boolean?,
      string?,
    ]
  ) => {
    const [element, data, format, , , name, readOnly, theme] = args;
    mounts += 1;
    readOnlyActive = readOnly === true;
    started.push({ data, format, name, readOnly, theme, argCount: args.length });
    if (mountGate) await mountGate();
    (element as { _attachCanvas?: () => void } | undefined)?._attachCanvas?.();
  },
  load: async (...args: [Uint8Array, string, string?, string?, AbortSignal?, boolean?]) => {
    const [data, format, document, name, signal, protectUnsaved] = args;
    if (signal?.aborted) throw new Error("The load was canceled");
    imported.push({
      data,
      format,
      document,
      name,
      argCount: args.length,
      ...(signal ? { signal } : {}),
      ...(protectUnsaved !== undefined ? { protectUnsaved } : {}),
    });
    if (document !== undefined && document !== activeTab) {
      throw new Error(`Document ${document} is not active`);
    }
    if (loadGate) await loadGate(signal);
    if (signal?.aborted) throw new Error("The load was canceled");
    if (document !== undefined && document !== activeTab) {
      throw new Error(`Document ${document} is no longer active`);
    }
    return {
      warnings,
      free() {
        freed += 1;
      },
    };
  },
  save: async (...args: [string, string?]) => {
    const [format, document] = args;
    savedCalls.push({ format, document, argCount: args.length });
    const target = document ?? activeTab;
    const entry = tabs.get(target);
    if (!entry) throw new Error(`Unknown document ${target}`);
    if (format === "png" || format === "pdf" || format === "cdx") {
      return new Uint8Array([format.charCodeAt(0), target.charCodeAt(target.length - 1)]);
    }
    return encoder.encode(`${format}:${target}:${entry.content}`);
  },
  documents: async () =>
    JSON.stringify(
      [...tabs.entries()].map(([id, entry]) => ({
        id,
        title: entry.title,
        active: id === activeTab,
        dirty: entry.dirty,
        revision: entry.revision,
      })),
    ),
  markSaved: async (...args: [string?, string?]) => {
    const [document, revision] = args;
    markSavedCalls.push({ document, revision, argCount: args.length });
    const target = document ?? activeTab;
    const entry = tabs.get(target);
    if (!entry) throw new Error(`Unknown document ${target}`);
    if (revision !== undefined && entry.revision !== revision) {
      throw new Error(`Stale revision ${revision} for ${target}`);
    }
    entry.dirty = false;
    dirty = [...tabs.values()].some((tab) => tab.dirty);
  },
  undo: async () => {
    undoCalls += 1;
    if (readOnlyActive) throw new Error("Cannot undo in read-only mode");
  },
  redo: async () => {
    redoCalls += 1;
    if (readOnlyActive) throw new Error("Cannot redo in read-only mode");
  },
  hostControlsVersion: () => 1,
  onChange(
    cb?: (detail?: { source: "user" | "host"; revision: string; document: string }) => void,
  ) {
    wasmCallbacks.change = cb;
  },
  isDirty: () => dirty,
  setWorker() {},
  onDirtyChange(cb?: (value: boolean) => void) {
    wasmCallbacks.dirty = cb;
  },
  onTitleChange(cb?: (value: string) => void) {
    wasmCallbacks.title = cb;
  },
  onTabChange(cb?: (id: string) => void) {
    wasmCallbacks.tab = cb;
  },
  onCrash(cb?: (message: string) => void) {
    wasmCallbacks.crash = cb;
  },
  onSave(
    cb?: (
      format: string,
      bytes: Uint8Array,
      details: { saveAs: boolean; name: string; document: string; revision: string },
    ) => Promise<boolean>,
  ) {
    onSaveRegistrations += 1;
    wasmCallbacks.save = cb;
  },
  onOpen(cb?: () => Promise<null | { data: Uint8Array; format: string; name?: string }>) {
    onOpenRegistrations += 1;
    wasmCallbacks.open = cb;
  },
  setXtb(cb?: (request: Uint8Array, signal: AbortSignal) => Promise<Uint8Array>) {
    setXtbCalls.push(cb);
    wasmCallbacks.xtb = cb;
  },
  destroy() {
    destroyed += 1;
  },
}));

class Element extends EventTarget {
  isConnected = true;
  style: Record<string, string> = {};
  attributes: Record<string, string> = {};
  replaced = 0;
  canvases: { label: string; isConnected: boolean; focus: (...args: unknown[]) => void }[] = [];
  focusCalls: unknown[][] = [];
  getAttribute(name: string) {
    return this.attributes[name] ?? null;
  }
  querySelectorAll(selector: string) {
    return selector === "canvas" ? [...this.canvases] : [];
  }
  querySelector(selector: string) {
    return selector === "canvas" ? (this.canvases[0] ?? null) : null;
  }
  contains(node: unknown) {
    return this.canvases.includes(node as (typeof this.canvases)[number]);
  }
  focus(...args: unknown[]) {
    this.focusCalls.push(["host", ...args]);
  }
  _attachCanvas() {
    this.canvases.push({
      label: "mounted",
      isConnected: true,
      focus: (...args: unknown[]) => this.focusCalls.push(["canvas", ...args]),
    });
  }
  replaceChildren() {
    this.canvases = [];
    this.replaced += 1;
  }
}
Object.assign(globalThis, {
  HTMLElement: Element,
  customElements: { get() {}, define() {} },
});
const { initEditor, mount } = await import("../src/editor.js");
const { ReshikiEditor } = await import("../src/element.js");

async function disconnect(element: InstanceType<typeof ReshikiEditor>) {
  (element as unknown as Element).isConnected = false;
  element.disconnectedCallback();
  await Promise.resolve();
}

test("a failed editor load is retried by the next call", async () => {
  await expect(initEditor()).rejects.toThrow("network error");
  await initEditor();
  expect(loads).toBe(2);
});

test("a src that answers with an HTTP error fires error and does not mount", async () => {
  const fetched = globalThis.fetch;
  globalThis.fetch = (async () =>
    new Response("<h1>Not found</h1>", { status: 404 })) as unknown as typeof fetch;
  try {
    const element = new ReshikiEditor();
    (element as unknown as Element).attributes.src = "missing.mol";
    const fired = new Promise<ErrorEvent>((resolve) =>
      element.addEventListener("error", (event) => resolve(event as ErrorEvent)),
    );
    element.connectedCallback();
    const event = await fired;
    expect(event.message).toBe("Could not load missing.mol: HTTP 404");
    await expect(element.ready).rejects.toThrow("HTTP 404");
    expect(mounts).toBe(0);
  } finally {
    globalThis.fetch = fetched;
  }
});

test("the element forwards load's copied import warnings", async () => {
  const element = new ReshikiEditor();
  element.connectedCallback();
  try {
    const result = await element.load("CCO", "smiles");
    expect(result).toEqual({ warnings });
    expect(result.warnings).not.toBe(warnings);
    expect(Array.isArray(result.warnings)).toBeTrue();
    expect(imported).toEqual([
      {
        data: new TextEncoder().encode("CCO"),
        format: "smiles",
        document: undefined,
        name: undefined,
        argCount: 2,
      },
    ]);
    expect(freed).toBe(1);
    result.warnings.push("Only in the caller's array");
    expect(warnings).toEqual(["First import warning", "Second import warning"]);
    expect(await element.save("mol", { document: "tab-2" })).toBe("mol:tab-2:c1ccccc1");
    expect(await element.exportImage("svg", { document: "tab-2" })).toBe("svg:tab-2:c1ccccc1");
  } finally {
    await disconnect(element);
  }
});

// Changes `src` (and `format`) the way the browser reports it, then waits for
// the load to settle. Answers the `beforeload` details the element fired.
async function changeSrc(
  element: InstanceType<typeof ReshikiEditor>,
  src: string,
  format?: string,
) {
  const attributes = (element as unknown as Element).attributes;
  const asked: unknown[] = [];
  const listen = (event: Event) => asked.push((event as CustomEvent).detail);
  element.addEventListener("beforeload", listen);
  const before = attributes.src ?? null;
  attributes.src = src;
  element.attributeChangedCallback("src", before, src);
  if (format) {
    attributes.format = format;
    element.attributeChangedCallback("format", null, format);
  }
  await new Promise((resolve) => setTimeout(resolve));
  element.removeEventListener("beforeload", listen);
  return asked;
}

test("a changed src loads the new drawing, unless the page prevents it", async () => {
  const fetched = globalThis.fetch;
  globalThis.fetch = (async (src: string) =>
    src === "missing.mol"
      ? new Response("", { status: 404 })
      : new Response(src)) as unknown as typeof fetch;
  const text = (data: Uint8Array) => new TextDecoder().decode(data);
  const element = new ReshikiEditor();
  try {
    // Attributes the element starts with are reported before it connects.
    element.attributeChangedCallback("src", null, "first.mol");
    element.connectedCallback();
    await element.ready;
    imported.length = 0;

    // Clean: the new drawing loads, with src and format changed together.
    expect(await changeSrc(element, "clean.mol", "mol")).toEqual([
      { src: "clean.mol", format: "mol", dirty: false },
    ]);
    expect(imported.map(({ data, format }) => [text(data), format])).toEqual([
      ["clean.mol", "mol"],
    ]);

    // Unsaved changes: the page is told, and the drawing loads as asked.
    dirty = true;
    expect(await changeSrc(element, "dirty.mol")).toEqual([
      { src: "dirty.mol", format: "mol", dirty: true },
    ]);
    expect(imported.map(({ data }) => text(data))).toEqual(["clean.mol", "dirty.mol"]);

    // Prevented, with and without unsaved changes: the drawing in front stays.
    const prevent = (event: Event) => event.preventDefault();
    element.addEventListener("beforeload", prevent);
    for (dirty of [true, false]) {
      expect(await changeSrc(element, `kept-${dirty}.mol`)).toEqual([
        { src: `kept-${dirty}.mol`, format: "mol", dirty },
      ]);
    }
    element.removeEventListener("beforeload", prevent);
    expect(imported).toHaveLength(2);

    // A src that cannot be loaded fires error and keeps the drawing.
    const errors: string[] = [];
    element.addEventListener("error", (event) => errors.push((event as ErrorEvent).message));
    await changeSrc(element, "missing.mol");
    expect(errors).toEqual(["Could not load missing.mol: HTTP 404"]);
    expect(imported).toHaveLength(2);
  } finally {
    await disconnect(element);
    dirty = false;
    globalThis.fetch = fetched;
  }
});

test("an earlier src never loads after a later change, also a prevented or removed one", async () => {
  const fetched = globalThis.fetch;
  const answers: Record<string, (response: Response) => void> = {};
  globalThis.fetch = ((src: string) =>
    new Promise<Response>((resolve) => (answers[src] = resolve))) as unknown as typeof fetch;
  const settle = () => new Promise((resolve) => setTimeout(resolve));
  const element = new ReshikiEditor();
  try {
    const attributes = (element as unknown as Element).attributes;
    element.connectedCallback();
    await element.ready;
    imported.length = 0;
    const errors: string[] = [];
    element.addEventListener("error", (event) => errors.push((event as ErrorEvent).message));
    const loaded = () => imported.map(({ data }) => new TextDecoder().decode(data));

    // The later change answers first; the earlier one neither loads nor reports its error.
    await changeSrc(element, "slow.mol");
    await changeSrc(element, "fast.mol");
    answers["fast.mol"](new Response("fast"));
    answers["slow.mol"](new Response("", { status: 404 }));
    await settle();
    expect(loaded()).toEqual(["fast"]);
    expect(errors).toEqual([]);

    // The page is asked when the file is here, so edits made meanwhile count.
    const asked: unknown[] = [];
    const prevent = (event: Event) => {
      asked.push((event as CustomEvent).detail);
      event.preventDefault();
    };
    element.addEventListener("beforeload", prevent);
    await changeSrc(element, "edited-meanwhile.mol");
    expect(asked).toEqual([]);
    dirty = true;
    answers["edited-meanwhile.mol"](new Response("lost edits"));
    await settle();
    expect(asked).toEqual([{ src: "edited-meanwhile.mol", format: "auto", dirty: true }]);
    element.removeEventListener("beforeload", prevent);

    // Preventing a later load does not let an earlier one through.
    element.addEventListener("beforeload", prevent);
    await changeSrc(element, "earlier.mol");
    await changeSrc(element, "later.mol");
    answers["later.mol"](new Response("later"));
    await settle();
    answers["earlier.mol"](new Response("earlier"));
    await settle();
    element.removeEventListener("beforeload", prevent);
    expect(loaded()).toEqual(["fast"]);

    // A listener that removes src keeps the drawing, as removing it always does.
    const remove = () => {
      delete attributes.src;
      element.attributeChangedCallback("src", "removed.mol", null);
    };
    element.addEventListener("beforeload", remove);
    await changeSrc(element, "removed.mol");
    answers["removed.mol"](new Response("removed"));
    await settle();
    element.removeEventListener("beforeload", remove);
    expect(loaded()).toEqual(["fast"]);

    // Removing src drops a load that is still on its way.
    await changeSrc(element, "pending.mol");
    delete attributes.src;
    element.attributeChangedCallback("src", "pending.mol", null);
    answers["pending.mol"](new Response("pending"));
    await settle();
    expect(loaded()).toEqual(["fast"]);
  } finally {
    await disconnect(element);
    dirty = false;
    globalThis.fetch = fetched;
  }
});

test("a src changed while the first file is on its way replaces it at the start", async () => {
  const fetched = globalThis.fetch;
  const answers: Record<string, (response: Response) => void> = {};
  const stopped: string[] = [];
  globalThis.fetch = ((src: string, { signal }: { signal: AbortSignal }) =>
    new Promise<Response>((resolve, reject) => {
      answers[src] = resolve;
      signal.addEventListener("abort", () => {
        stopped.push(src);
        reject(signal.reason);
      });
    })) as unknown as typeof fetch;
  const settle = () => new Promise((resolve) => setTimeout(resolve));
  const text = ({ data, format }: { data?: Uint8Array; format: string }) => [
    new TextDecoder().decode(data),
    format,
  ];
  const element = new ReshikiEditor();
  try {
    const attributes = (element as unknown as Element).attributes;
    const errors: string[] = [];
    element.addEventListener("error", (event) => errors.push((event as ErrorEvent).message));
    Object.assign(attributes, { src: "a.mol", format: "mol" });
    element.connectedCallback();
    // The page changes both while the first file is still on its way; that
    // file never arrives.
    Object.assign(attributes, { src: "b.cdx", format: "cdx" });
    element.attributeChangedCallback("src", "a.mol", "b.cdx");
    element.attributeChangedCallback("format", "mol", "cdx");
    started.length = 0;
    imported.length = 0;
    await settle();
    expect(stopped).toEqual(["a.mol"]);
    answers["b.cdx"](new Response("b"));
    await element.ready;
    await settle();
    // The editor starts with the new pair, and does not load it a second time.
    expect(started.map(text)).toEqual([["b", "cdx"]]);
    expect(imported).toEqual([]);
    expect(errors).toEqual([]);
  } finally {
    await disconnect(element);
    globalThis.fetch = fetched;
  }
});

test("a changed src starts an editor whose first src could not be loaded", async () => {
  const fetched = globalThis.fetch;
  globalThis.fetch = (async (src: string) =>
    src === "typo.mol"
      ? new Response("", { status: 404 })
      : new Response(src)) as unknown as typeof fetch;
  const element = new ReshikiEditor();
  try {
    const errors: string[] = [];
    element.addEventListener("error", (event) => errors.push((event as ErrorEvent).message));
    (element as unknown as Element).attributes.src = "typo.mol";
    element.connectedCallback();
    await expect(element.ready).rejects.toThrow("HTTP 404");
    started.length = 0;
    await changeSrc(element, "right.mol");
    await element.ready;
    expect(errors).toEqual(["Could not load typo.mol: HTTP 404"]);
    expect(started.map(({ data }) => new TextDecoder().decode(data))).toEqual(["right.mol"]);
  } finally {
    await disconnect(element);
    globalThis.fetch = fetched;
  }
});

test("mount() exposes tab-safe documents, onTabChange, targeted load/save/exportImage and teardown", async () => {
  const host = new Element();
  const seenTabs: string[] = [];
  const seenChanges: number[] = [];
  const originalError = console.error;
  const loggedErrors: unknown[] = [];
  console.error = (...args: unknown[]) => loggedErrors.push(args);
  imported.length = 0;
  savedCalls.length = 0;
  activeTab = "tab-1";
  destroyed = 0;
  try {
    const editor = await mount(host as unknown as HTMLElement, {
      onTabChange: (id) => seenTabs.push(`opt:${id}`),
    });

    // Parsed document records from JSON string, including opaque revision.
    expect(await editor.documents()).toEqual([
      { id: "tab-1", title: "First", active: true, dirty: false, revision: "rev-1" },
      { id: "tab-2", title: "Second", active: false, dirty: true, revision: "rev-2" },
    ]);

    // Old calls preserve 2-arg load / 1-arg save and text vs binary output types.
    expect(await editor.load("CCO", "smiles")).toEqual({ warnings });
    expect(imported.at(-1)?.argCount).toBe(2);
    expect(await editor.save()).toBe("rsk:tab-1:CCO");
    expect(savedCalls.at(-1)).toEqual({ format: "rsk", document: undefined, argCount: 1 });
    expect(await editor.exportImage()).toBe("svg:tab-1:CCO");
    expect(await editor.save("png")).toBeInstanceOf(Uint8Array);
    expect(await editor.exportImage("pdf")).toBeInstanceOf(Uint8Array);
    await expect(editor.exportImage("mol" as "svg")).rejects.toThrow("Unknown image format mol");

    // Targeted save/exportImage reads named background tab or rejects unknown tab.
    expect(await editor.save("mol", { document: "tab-2" })).toBe("mol:tab-2:c1ccccc1");
    expect(savedCalls.at(-1)).toEqual({ format: "mol", document: "tab-2", argCount: 2 });
    const bgPng = await editor.exportImage("png", { document: "tab-2" });
    expect(bgPng).toBeInstanceOf(Uint8Array);
    expect(Array.from(bgPng)).toEqual(["p".charCodeAt(0), "2".charCodeAt(0)]);
    await expect(editor.save("rsk", { document: "missing" })).rejects.toThrow(
      "Unknown document missing",
    );
    await expect(editor.save("rsk", { document: "" })).rejects.toThrow("Unknown document ");

    // Targeted load requires target in front and rejects if target changes while pending.
    expect(await editor.load("C", "smiles", { document: "tab-1" })).toEqual({ warnings });
    expect(imported.at(-1)?.argCount).toBe(3);
    await expect(editor.load("C", "smiles", { document: "tab-2" })).rejects.toThrow(
      "Document tab-2 is not active",
    );
    let releaseLoad!: () => void;
    loadGate = () => new Promise<void>((resolve) => (releaseLoad = resolve));
    const pendingLoad = editor.load("CC", "smiles", { document: "tab-1" });
    activeTab = "tab-2";
    wasmCallbacks.tab?.("tab-2");
    releaseLoad();
    await expect(pendingLoad).rejects.toThrow("Document tab-1 is no longer active");
    loadGate = undefined;

    // Invalid option values reject without silently targeting the active tab.
    await expect(
      editor.load("C", "smiles", { document: null as unknown as string }),
    ).rejects.toThrow(TypeError);
    await expect(editor.save("rsk", null as unknown as { document?: string })).rejects.toThrow(
      TypeError,
    );

    // onTabChange supports independent unsubscribes and isolates throwing listeners.
    const dup = (id: string) => seenTabs.push(`dup:${id}`);
    const stopA = editor.onTabChange(dup);
    const stopB = editor.onTabChange(dup);
    editor.onTabChange(() => {
      throw new Error("tab listener error");
    });
    editor.onTabChange((id) => seenTabs.push(`after:${id}`));
    editor.onChange(() => seenChanges.push(1));
    wasmCallbacks.tab?.("tab-1");
    stopA();
    wasmCallbacks.tab?.("tab-2");
    stopB();
    expect(seenTabs).toEqual([
      "opt:tab-2",
      "opt:tab-1",
      "dup:tab-1",
      "dup:tab-1",
      "after:tab-1",
      "opt:tab-2",
      "dup:tab-2",
      "after:tab-2",
    ]);
    expect(loggedErrors).toHaveLength(2);

    // destroy() clears listeners, is idempotent, and empties the host element.
    editor.destroy();
    editor.destroy();
    expect(destroyed).toBe(1);
    expect(host.replaced).toBe(1);
    wasmCallbacks.tab?.("tab-1");
    wasmCallbacks.change?.();
    expect(seenChanges).toEqual([]);
    expect(seenTabs).toHaveLength(8);
  } finally {
    loadGate = undefined;
    activeTab = "tab-1";
    console.error = originalError;
  }
});

// Observable callback order on tab switches matches Rust and embed():
// onTabChange runs before onChange, followed by onDirtyChange when dirty flips,
// and editor.isDirty() already reflects the updated state in each callback.
test("mount() preserves tab-before-change-before-dirty callback order and isDirty() in each callback", async () => {
  const host = new Element();
  const log: string[] = [];
  const originalError = console.error;
  const loggedErrors: unknown[] = [];
  console.error = (...args: unknown[]) => loggedErrors.push(args);
  activeTab = "tab-1";
  dirty = false;
  try {
    const editor = await mount(host as unknown as HTMLElement, {
      onTabChange: (id) => log.push(`tab:${id}:dirty=${editor.isDirty()}`),
      onChange: () => log.push(`change:dirty=${editor.isDirty()}`),
      onDirtyChange: (value) => log.push(`dirty:${value}:dirty=${editor.isDirty()}`),
    });

    // Models one Rust update(): host.dirty updates before any callback fires,
    // then tab_changed (if active tab changed), changed, and dirty_changed run.
    const step = (next: { tab?: string; changed?: boolean; dirty?: boolean }) => {
      const prevTab = activeTab;
      const prevDirty = dirty;
      if (next.tab !== undefined) activeTab = next.tab;
      if (next.dirty !== undefined) dirty = next.dirty;
      const tabChanged = activeTab !== prevTab;
      if (tabChanged) wasmCallbacks.tab?.(activeTab);
      if (tabChanged || next.changed) wasmCallbacks.change?.();
      if (dirty !== prevDirty) wasmCallbacks.dirty?.(dirty);
    };

    // 1. Edit active tab (clean -> dirty).
    step({ changed: true, dirty: true });
    // 2. Switch to clean tab while another tab stays dirty (tab -> change, no dirty flip).
    step({ tab: "tab-2", dirty: true });
    // 3. Edit while already dirty (change only).
    step({ changed: true, dirty: true });
    // 4. Close/discard dirty tab switching back to clean tab (tab -> change -> dirty false).
    step({ tab: "tab-1", dirty: false });
    // 5. Switch/open dirty tab from clean state (tab -> change -> dirty true).
    step({ tab: "tab-2", dirty: true });

    expect(log).toEqual([
      "change:dirty=true",
      "dirty:true:dirty=true",
      "tab:tab-2:dirty=true",
      "change:dirty=true",
      "change:dirty=true",
      "tab:tab-1:dirty=false",
      "change:dirty=false",
      "dirty:false:dirty=false",
      "tab:tab-2:dirty=true",
      "change:dirty=true",
      "dirty:true:dirty=true",
    ]);
    expect(editor.isDirty()).toBe(true);

    // Throwing in onTabChange does not block later listeners or change/dirty delivery.
    const isolated: string[] = [];
    editor.onTabChange(() => {
      throw new Error("tab callback error");
    });
    editor.onTabChange((id) => isolated.push(`tab:${id}:${editor.isDirty()}`));
    editor.onChange(() => isolated.push(`change:${editor.isDirty()}`));
    editor.onDirtyChange((value) => isolated.push(`dirty:${value}:${editor.isDirty()}`));
    step({ tab: "tab-1", dirty: false });
    expect(isolated).toEqual(["tab:tab-1:false", "change:false", "dirty:false:false"]);
    expect(loggedErrors).toHaveLength(1);

    editor.destroy();
    expect(editor.isDirty()).toBe(false);

    // Destroying inside onTabChange resets isDirty() to false and stops later callbacks.
    const afterDestroy: string[] = [];
    const doomed = await mount(new Element() as unknown as HTMLElement, {
      onTabChange: () => doomed.destroy(),
      onChange: () => afterDestroy.push("change"),
      onDirtyChange: () => afterDestroy.push("dirty"),
    });
    doomed.onTabChange(() => afterDestroy.push("second-tab"));
    step({ tab: "tab-2", dirty: true });
    expect(doomed.isDirty()).toBe(false);
    expect(afterDestroy).toEqual([]);
  } finally {
    dirty = false;
    activeTab = "tab-1";
    console.error = originalError;
  }
});

test("mount() supports name, load options.name, markSaved, onChange detail and opted-in hooks", async () => {
  const host = new Element();
  started.length = 0;
  imported.length = 0;
  markSavedCalls.length = 0;
  onSaveRegistrations = 0;
  onOpenRegistrations = 0;
  activeTab = "tab-1";
  tabs.get("tab-1")!.dirty = true;
  tabs.get("tab-1")!.revision = "rev-1";
  tabs.get("tab-2")!.dirty = true;
  tabs.get("tab-2")!.revision = "rev-2";
  dirty = true;
  try {
    // Invalid mount options reject before calling wasm.mount.
    await expect(
      mount(host as unknown as HTMLElement, { name: 123 as unknown as string }),
    ).rejects.toThrow(TypeError);
    await expect(
      mount(host as unknown as HTMLElement, { onSave: "nope" as unknown as () => boolean }),
    ).rejects.toThrow(TypeError);
    await expect(
      mount(host as unknown as HTMLElement, { onOpen: 42 as unknown as () => null }),
    ).rejects.toThrow(TypeError);
    expect(started).toHaveLength(0);

    // Without onSave/onOpen, hooks are not registered with wasm; without name, mount keeps 5 args.
    const plain = await mount(host as unknown as HTMLElement);
    expect(started.at(-1)?.argCount).toBe(5);
    expect(onSaveRegistrations).toBe(0);
    expect(onOpenRegistrations).toBe(0);
    plain.destroy();

    // With name, onSave and onOpen, mount forwards name (6 args) and registers hooks.
    const changes: unknown[] = [];
    let saveBehavior: "save" | "cancel" | "undefined" | "throw" | "reject" = "save";
    let openBehavior: "bytes" | "string" | "null" | "undefined" | "invalid" | "throw" | "reject" =
      "bytes";
    const saveCalls: unknown[] = [];
    const editor = await mount(host as unknown as HTMLElement, {
      name: "aspirin.rsk",
      onChange: (detail) => changes.push(detail),
      onSave: async (format, bytes, details) => {
        saveCalls.push({ format, bytes, details });
        if (saveBehavior === "cancel") return false;
        if (saveBehavior === "undefined") return undefined as unknown as boolean;
        if (saveBehavior === "throw") throw new Error("disk full");
        if (saveBehavior === "reject") return Promise.reject(new Error("permission denied"));
        return true;
      },
      onOpen: async () => {
        if (openBehavior === "null") return null;
        if (openBehavior === "undefined") return undefined;
        if (openBehavior === "invalid") return { format: "mol" } as unknown as { data: string };
        if (openBehavior === "throw") throw new Error("open cancelled badly");
        if (openBehavior === "reject") return Promise.reject(new Error("storage offline"));
        if (openBehavior === "string") return { data: "CCO", name: "ethanol.smi" };
        return { data: new Uint8Array([1, 2, 3]), format: "rsk", name: "opened.rsk" };
      },
    });
    expect(started.at(-1)?.argCount).toBe(6);
    expect(started.at(-1)?.name).toBe("aspirin.rsk");
    expect(onSaveRegistrations).toBe(1);
    expect(onOpenRegistrations).toBe(1);

    // load() with name and document preserves arities and rejects invalid names.
    await editor.load("CCO", "smiles", { name: "ethanol.smi" });
    expect(imported.at(-1)).toMatchObject({
      format: "smiles",
      document: undefined,
      name: "ethanol.smi",
      argCount: 4,
    });
    await editor.load("CC", "smiles", { document: "tab-1", name: "ethane.smi" });
    expect(imported.at(-1)).toMatchObject({
      format: "smiles",
      document: "tab-1",
      name: "ethane.smi",
      argCount: 4,
    });
    await expect(editor.load("C", "smiles", { name: 99 as unknown as string })).rejects.toThrow(
      TypeError,
    );

    // onChange receives { source, revision, document } detail for user and host changes.
    wasmCallbacks.change?.({ source: "host", revision: "rev-1", document: "tab-1" });
    wasmCallbacks.change?.({ source: "user", revision: "rev-2", document: "tab-1" });
    expect(changes).toEqual([
      { source: "host", revision: "rev-1", document: "tab-1" },
      { source: "user", revision: "rev-2", document: "tab-1" },
    ]);

    // markSaved() supports untargeted, document, revision, both, and rejects stale/invalid options.
    await editor.markSaved();
    expect(markSavedCalls.at(-1)).toEqual({
      document: undefined,
      revision: undefined,
      argCount: 0,
    });
    await editor.markSaved({ document: "tab-2" });
    expect(markSavedCalls.at(-1)).toEqual({ document: "tab-2", revision: undefined, argCount: 1 });
    await editor.markSaved({ revision: "rev-1" });
    expect(markSavedCalls.at(-1)).toEqual({ document: undefined, revision: "rev-1", argCount: 2 });
    await editor.markSaved({ document: "tab-2", revision: "rev-2" });
    expect(markSavedCalls.at(-1)).toEqual({ document: "tab-2", revision: "rev-2", argCount: 2 });
    await expect(editor.markSaved({ document: "tab-1", revision: "stale" })).rejects.toThrow(
      "Stale revision stale for tab-1",
    );
    await expect(editor.markSaved(null as unknown as Record<string, never>)).rejects.toThrow(
      TypeError,
    );
    await expect(editor.markSaved({ revision: 123 as unknown as string })).rejects.toThrow(
      TypeError,
    );

    // onSave hook: success, cancellation, non-true return, sync throw and async rejection.
    const details = { saveAs: false, name: "aspirin.rsk", document: "tab-1", revision: "rev-1" };
    expect(await wasmCallbacks.save?.("rsk", new Uint8Array([9, 8]), details)).toBe(true);
    expect(saveCalls.at(-1)).toEqual({ format: "rsk", bytes: new Uint8Array([9, 8]), details });
    saveBehavior = "cancel";
    expect(
      await wasmCallbacks.save?.("rsk", new Uint8Array([9]), { ...details, saveAs: true }),
    ).toBe(false);
    saveBehavior = "undefined";
    await expect(wasmCallbacks.save?.("rsk", new Uint8Array([9]), details)).rejects.toThrow(
      TypeError,
    );
    saveBehavior = "throw";
    await expect(wasmCallbacks.save?.("rsk", new Uint8Array([9]), details)).rejects.toThrow(
      "disk full",
    );
    saveBehavior = "reject";
    await expect(wasmCallbacks.save?.("rsk", new Uint8Array([9]), details)).rejects.toThrow(
      "permission denied",
    );

    // onOpen hook: bytes, string->Uint8Array with default format, cancellation, invalid, rejection.
    expect(await wasmCallbacks.open?.()).toEqual({
      data: new Uint8Array([1, 2, 3]),
      format: "rsk",
      name: "opened.rsk",
    });
    openBehavior = "string";
    expect(await wasmCallbacks.open?.()).toEqual({
      data: encoder.encode("CCO"),
      format: "auto",
      name: "ethanol.smi",
    });
    openBehavior = "null";
    expect(await wasmCallbacks.open?.()).toBeNull();
    openBehavior = "undefined";
    expect(await wasmCallbacks.open?.()).toBeNull();
    openBehavior = "invalid";
    await expect(wasmCallbacks.open?.()).rejects.toThrow(TypeError);
    openBehavior = "throw";
    await expect(wasmCallbacks.open?.()).rejects.toThrow("open cancelled badly");
    openBehavior = "reject";
    await expect(wasmCallbacks.open?.()).rejects.toThrow("storage offline");

    // Teardown detaches hooks: wasm handlers are cleared and late calls return false/null.
    const callsBeforeDestroy = saveCalls.length;
    saveBehavior = "save";
    openBehavior = "bytes";
    const detachedSave = wasmCallbacks.save;
    const detachedOpen = wasmCallbacks.open;
    editor.destroy();
    expect(wasmCallbacks.save).toBeUndefined();
    expect(wasmCallbacks.open).toBeUndefined();
    expect(await detachedSave?.("rsk", new Uint8Array([1]), details)).toBe(false);
    expect(await detachedOpen?.()).toBeNull();
    expect(saveCalls).toHaveLength(callsBeforeDestroy);

    // Teardown while a hook is pending resolves to false/null safely.
    let resolveSave!: (value: boolean) => void;
    let resolveOpen!: (value: { data: string; format: "smiles" }) => void;
    const pendingHost = await mount(new Element() as unknown as HTMLElement, {
      onSave: () => new Promise<boolean>((resolve) => (resolveSave = resolve)),
      onOpen: () =>
        new Promise<{ data: string; format: "smiles" }>((resolve) => (resolveOpen = resolve)),
    });
    const pendingSave = wasmCallbacks.save?.("rsk", new Uint8Array([1]), details);
    const pendingOpen = wasmCallbacks.open?.();
    pendingHost.destroy();
    resolveSave(true);
    resolveOpen({ data: "CCO", format: "smiles" });
    expect(await pendingSave).toBe(false);
    expect(await pendingOpen).toBeNull();
  } finally {
    tabs.get("tab-1")!.dirty = false;
    tabs.get("tab-2")!.dirty = true;
    dirty = false;
    activeTab = "tab-1";
  }
});

test("<reshiki-editor> forwards name, change detail, documents() and markSaved()", async () => {
  const fetched = globalThis.fetch;
  globalThis.fetch = (async (src: string) => new Response(src)) as unknown as typeof fetch;
  started.length = 0;
  imported.length = 0;
  markSavedCalls.length = 0;
  tabs.get("tab-1")!.dirty = true;
  const element = new ReshikiEditor();
  try {
    Object.assign((element as unknown as Element).attributes, {
      src: "caffeine.mol",
      format: "mol",
      name: "caffeine.mol",
    });
    const changeDetails: unknown[] = [];
    element.addEventListener("change", (event) =>
      changeDetails.push((event as CustomEvent).detail),
    );
    element.connectedCallback();
    await element.ready;
    expect(started.at(-1)?.name).toBe("caffeine.mol");

    wasmCallbacks.change?.({ source: "user", revision: "rev-1", document: "tab-1" });
    expect(changeDetails).toEqual([{ source: "user", revision: "rev-1", document: "tab-1" }]);

    expect(await element.documents()).toEqual([
      { id: "tab-1", title: "First", active: true, dirty: true, revision: "rev-1" },
      { id: "tab-2", title: "Second", active: false, dirty: true, revision: "rev-2" },
    ]);
    await element.markSaved({ document: "tab-1", revision: "rev-1" });
    expect(markSavedCalls.at(-1)).toEqual({ document: "tab-1", revision: "rev-1", argCount: 2 });

    await changeSrc(element, "aspirin.mol");
    expect(imported.at(-1)).toMatchObject({ name: "caffeine.mol", argCount: 5 });
    expect(imported.at(-1)?.signal).toBeInstanceOf(AbortSignal);
  } finally {
    await disconnect(element);
    tabs.get("tab-1")!.dirty = false;
    globalThis.fetch = fetched;
  }
});

test("<reshiki-editor> supports read-only and theme mount attributes, undo/redo, protectUnsaved, and native focus semantics", async () => {
  started.length = 0;
  imported.length = 0;
  undoCalls = 0;
  redoCalls = 0;

  // Editable element with theme="light" and pre-existing decoy canvas.
  const editable = new ReshikiEditor();
  const editableHost = editable as unknown as Element;
  editableHost.canvases.push({
    label: "decoy",
    isConnected: true,
    focus: (...args: unknown[]) => editableHost.focusCalls.push(["decoy", ...args]),
  });
  editableHost.attributes.theme = "light";
  editableHost.attributes["read-only"] = "false";

  // Before mount: synchronous native focus falls back to HTMLElement.focus and returns undefined.
  expect(editable.focus({ preventScroll: true })).toBeUndefined();
  expect(editableHost.focusCalls).toEqual([["host", { preventScroll: true }]]);
  editableHost.focusCalls.length = 0;

  editable.connectedCallback();
  await editable.ready;
  expect(started.at(-1)).toMatchObject({ readOnly: false, theme: "light", argCount: 8 });

  // While live: synchronous focus() returns undefined and focuses the mounted canvas, not decoy.
  expect(editable.focus()).toBeUndefined();
  expect(editable.focus({ preventScroll: true })).toBeUndefined();
  expect(editableHost.focusCalls).toEqual([["canvas"], ["canvas", { preventScroll: true }]]);

  await editable.load("CCO", "smiles", { protectUnsaved: true });
  expect(imported.at(-1)).toMatchObject({ protectUnsaved: true, argCount: 6 });
  await editable.undo();
  await editable.redo();
  expect([undoCalls, redoCalls]).toEqual([1, 1]);

  await disconnect(editable);
  editableHost.focusCalls.length = 0;
  expect(editable.focus()).toBeUndefined();
  expect(editableHost.focusCalls).toEqual([["host"]]);

  // Boolean `read-only` attribute + `theme="dark"` mounts read-only; undo/redo reject.
  const ro = new ReshikiEditor();
  const roHost = ro as unknown as Element;
  roHost.attributes["read-only"] = "";
  roHost.attributes.theme = "dark";
  ro.connectedCallback();
  await ro.ready;
  expect(started.at(-1)).toMatchObject({ readOnly: true, theme: "dark", argCount: 8 });
  await expect(ro.undo()).rejects.toThrow("read-only");
  await expect(ro.redo()).rejects.toThrow("read-only");
  await disconnect(ro);

  // Invalid theme or read-only attribute rejects startup and fires error.
  for (const attrs of [{ theme: "invalid" }, { "read-only": "maybe" }]) {
    const bad = new ReshikiEditor();
    Object.assign((bad as unknown as Element).attributes, attrs);
    const errors: string[] = [];
    bad.addEventListener("error", (event) => errors.push((event as ErrorEvent).message));
    bad.connectedCallback();
    await expect(bad.ready).rejects.toThrow(TypeError);
    expect(errors).toHaveLength(1);
    await disconnect(bad);
  }
});

test("<reshiki-editor> real disconnect aborts stale fetch, destroys and clears handle for reconnect, while preserving sync moves", async () => {
  const fetched = globalThis.fetch;
  const aborted: string[] = [];
  const answers: Record<string, (response: Response) => void> = {};
  globalThis.fetch = ((src: string, init?: RequestInit) =>
    new Promise<Response>((resolve, reject) => {
      answers[src] = resolve;
      init?.signal?.addEventListener("abort", () => {
        aborted.push(src);
        reject(init.signal?.reason ?? new Error("aborted"));
      });
    })) as unknown as typeof fetch;
  const element = new ReshikiEditor();
  const host = element as unknown as Element;
  const errors: string[] = [];
  element.addEventListener("error", (event) => errors.push((event as ErrorEvent).message));
  try {
    // 1. Synchronous move while initial fetch is in flight keeps the fetch alive.
    host.attributes.src = "moving.mol";
    element.connectedCallback();
    host.isConnected = false;
    element.disconnectedCallback();
    host.isConnected = true;
    element.connectedCallback();
    await Promise.resolve();
    expect(aborted).toEqual([]);
    answers["moving.mol"](new Response("moving"));
    await element.ready;
    expect(errors).toEqual([]);

    // 2. Synchronous move after mount keeps the running editor alive.
    const destroyedBeforeMove = destroyed;
    host.isConnected = false;
    element.disconnectedCallback();
    host.isConnected = true;
    element.connectedCallback();
    await Promise.resolve();
    expect(destroyed).toBe(destroyedBeforeMove);
    expect(await element.save("smiles")).toBe("smiles:tab-1:CCO");

    // 3. Real disconnect destroys the editor and clears the handle so reconnect mounts again.
    await disconnect(element);
    expect(destroyed).toBe(destroyedBeforeMove + 1);
    await expect(element.ready).rejects.toThrow("The element is not in a page");

    // 4. Real disconnect during initial fetch aborts it without firing error, and reconnect starts fresh.
    host.isConnected = true;
    host.attributes.src = "stale.mol";
    const mountsBeforeStale = mounts;
    element.connectedCallback();
    const staleReady = element.ready;
    await disconnect(element);
    await expect(staleReady).rejects.toThrow("The editor was removed");
    expect(aborted).toEqual(["stale.mol"]);
    expect(mounts).toBe(mountsBeforeStale);
    expect(errors).toEqual([]);

    host.isConnected = true;
    host.attributes.src = "fresh.mol";
    element.connectedCallback();
    answers["fresh.mol"](new Response("fresh"));
    await element.ready;
    expect(mounts).toBe(mountsBeforeStale + 1);
    expect(errors).toEqual([]);
  } finally {
    await disconnect(element);
    globalThis.fetch = fetched;
  }
});

test("<reshiki-editor> keeps late reload and mount completions from mutating a reconnected editor", async () => {
  const fetched = globalThis.fetch;
  // Fetch ignores AbortSignal to verify late completions are still fenced out.
  const answers: Record<string, (response: Response) => void> = {};
  globalThis.fetch = ((src: string) =>
    new Promise<Response>((resolve) => (answers[src] = resolve))) as unknown as typeof fetch;
  const element = new ReshikiEditor();
  const host = element as unknown as Element;
  const readyEvents: number[] = [];
  const beforeLoads: unknown[] = [];
  element.addEventListener("ready", () => readyEvents.push(1));
  element.addEventListener("beforeload", (event) =>
    beforeLoads.push((event as CustomEvent).detail),
  );
  try {
    // 1. Late reload fetch from a disconnected session must not mutate the reconnected editor.
    element.connectedCallback();
    await element.ready;
    imported.length = 0;
    await changeSrc(element, "late-reload.mol");
    await disconnect(element);

    host.isConnected = true;
    delete host.attributes.src;
    element.connectedCallback();
    await element.ready;
    answers["late-reload.mol"](new Response("stale data"));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(beforeLoads).toEqual([]);
    expect(imported).toEqual([]);
    await disconnect(element);

    // 2. Real disconnect while mount() is pending destroys the late editor and lets reconnect succeed.
    readyEvents.length = 0;
    const destroyedBefore = destroyed;
    let releaseFirstMount!: () => void;
    let firstMount = true;
    mountGate = () => {
      if (!firstMount) return Promise.resolve();
      firstMount = false;
      return new Promise<void>((resolve) => (releaseFirstMount = resolve));
    };
    host.isConnected = true;
    element.connectedCallback();
    const firstReady = element.ready;
    await new Promise((resolve) => setTimeout(resolve, 0));
    await disconnect(element);

    host.isConnected = true;
    element.connectedCallback();
    const secondReady = element.ready;
    releaseFirstMount();
    await expect(firstReady).rejects.toThrow("The editor was removed");
    await secondReady;
    expect(destroyed).toBe(destroyedBefore + 1);
    expect(readyEvents).toHaveLength(1);
  } finally {
    mountGate = undefined;
    await disconnect(element);
    globalThis.fetch = fetched;
  }
});

test("replacing an editor in one DOM update releases the previous editor first in either order", async () => {
  const fetched = globalThis.fetch;
  globalThis.fetch = (async (src: string) => new Response(src)) as unknown as typeof fetch;
  const first = new ReshikiEditor();
  const second = new ReshikiEditor();
  const third = new ReshikiEditor();
  const fourth = new ReshikiEditor();
  const conflict = new ReshikiEditor();
  const moveConflict = new ReshikiEditor();
  const secondErrors: string[] = [];
  const thirdErrors: string[] = [];
  const fourthErrors: string[] = [];
  const conflictErrors: string[] = [];
  const moveConflictErrors: string[] = [];
  second.addEventListener("error", (event) => secondErrors.push((event as ErrorEvent).message));
  third.addEventListener("error", (event) => thirdErrors.push((event as ErrorEvent).message));
  fourth.addEventListener("error", (event) => fourthErrors.push((event as ErrorEvent).message));
  conflict.addEventListener("error", (event) => conflictErrors.push((event as ErrorEvent).message));
  moveConflict.addEventListener("error", (event) =>
    moveConflictErrors.push((event as ErrorEvent).message),
  );
  try {
    // 1. Remove-before-insert of a live editor.
    first.connectedCallback();
    await first.ready;
    const destroyedBeforeRemoveFirst = destroyed;
    (first as unknown as Element).isConnected = false;
    first.disconnectedCallback();
    second.connectedCallback();
    await second.ready;
    expect((first as unknown as Element).replaced).toBe(1);
    expect(destroyed).toBe(destroyedBeforeRemoveFirst + 1);
    expect(secondErrors).toEqual([]);

    // 2. Insert-before-remove of a live editor (no src on replacement), including aborting an in-flight reload.
    let releaseReload!: () => void;
    let reloadSignal: AbortSignal | undefined;
    loadGate = (signal?: AbortSignal) => {
      reloadSignal = signal;
      return new Promise<void>((resolve) => (releaseReload = resolve));
    };
    await changeSrc(second, "inflight.mol");
    expect(reloadSignal).toBeInstanceOf(AbortSignal);
    expect(reloadSignal?.aborted).toBe(false);
    const destroyedBeforeInsertFirst = destroyed;
    third.connectedCallback();
    (second as unknown as Element).isConnected = false;
    second.disconnectedCallback();
    await third.ready;
    expect(reloadSignal?.aborted).toBe(true);
    releaseReload();
    loadGate = undefined;
    expect((second as unknown as Element).replaced).toBe(1);
    expect(destroyed).toBe(destroyedBeforeInsertFirst + 1);
    expect(thirdErrors).toEqual([]);
    expect(await third.save("smiles")).toBe("smiles:tab-1:CCO");

    // 3. True simultaneous live mount still rejects immediately.
    conflict.connectedCallback();
    await expect(conflict.ready).rejects.toThrow("already mounted");
    expect(conflictErrors).toHaveLength(1);
    await disconnect(conflict);

    // 4. Simultaneous mount during a synchronous move of the live owner rejects and keeps the moved editor alive.
    const destroyedBeforeMove = destroyed;
    moveConflict.connectedCallback();
    (third as unknown as Element).isConnected = false;
    third.disconnectedCallback();
    (third as unknown as Element).isConnected = true;
    third.connectedCallback();
    await expect(moveConflict.ready).rejects.toThrow("already mounted");
    expect(moveConflictErrors).toHaveLength(1);
    expect(destroyed).toBe(destroyedBeforeMove);
    expect(await third.save("smiles")).toBe("smiles:tab-1:CCO");
    await disconnect(moveConflict);
    await disconnect(third);

    // 5. Insert-before-remove while the previous editor is still mounting waits for teardown.
    let releaseMount!: () => void;
    let enteredMount!: () => void;
    const entered = new Promise<void>((resolve) => (enteredMount = resolve));
    let gated = true;
    mountGate = () => {
      if (!gated) return Promise.resolve();
      gated = false;
      enteredMount();
      return new Promise<void>((resolve) => (releaseMount = resolve));
    };
    const mounting = new ReshikiEditor();
    const mountingErrors: string[] = [];
    mounting.addEventListener("error", (event) =>
      mountingErrors.push((event as ErrorEvent).message),
    );
    mounting.connectedCallback();
    const mountingReady = mounting.ready;
    await entered;
    const destroyedBeforeMountingHandoff = destroyed;
    fourth.connectedCallback();
    (mounting as unknown as Element).isConnected = false;
    mounting.disconnectedCallback();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(fourthErrors).toEqual([]);
    releaseMount();
    await expect(mountingReady).rejects.toThrow("The editor was removed");
    await fourth.ready;
    expect(mountingErrors).toEqual([]);
    expect(destroyed).toBe(destroyedBeforeMountingHandoff + 1);
    expect(fourthErrors).toEqual([]);
    expect(await fourth.save("smiles")).toBe("smiles:tab-1:CCO");
  } finally {
    loadGate = undefined;
    mountGate = undefined;
    globalThis.fetch = fetched;
    await disconnect(first);
    await disconnect(second);
    await disconnect(third);
    await disconnect(fourth);
    await disconnect(conflict);
    await disconnect(moveConflict);
  }
});

test("replacing a still-mounting editor with a different element waits for teardown while simultaneous live mounts reject", async () => {
  const destroyedBefore = destroyed;
  let releaseMount!: () => void;
  let failMount!: (error: Error) => void;
  let enteredMount!: () => void;
  let entered = new Promise<void>((resolve) => (enteredMount = resolve));
  let gated = true;
  mountGate = () => {
    if (!gated) return Promise.resolve();
    gated = false;
    enteredMount();
    return new Promise<void>((resolve, reject) => {
      releaseMount = resolve;
      failMount = reject;
    });
  };

  const first = new ReshikiEditor();
  const second = new ReshikiEditor();
  const third = new ReshikiEditor();
  const firstErrors: string[] = [];
  const firstReadyEvents: number[] = [];
  const secondErrors: string[] = [];
  const thirdErrors: string[] = [];
  first.addEventListener("error", (event) => firstErrors.push((event as ErrorEvent).message));
  first.addEventListener("ready", () => firstReadyEvents.push(1));
  second.addEventListener("error", (event) => secondErrors.push((event as ErrorEvent).message));
  third.addEventListener("error", (event) => thirdErrors.push((event as ErrorEvent).message));

  try {
    // 1. Simultaneous live mount while first is still mounting rejects immediately without clobbering first.
    first.connectedCallback();
    const firstReady = first.ready;
    await entered;

    second.connectedCallback();
    await expect(second.ready).rejects.toThrow("already mounted");
    expect(secondErrors).toHaveLength(1);
    await disconnect(second);

    // 2. Cold replacement of still-mounting first with a different element (third) waits, then succeeds.
    (first as unknown as Element).isConnected = false;
    first.disconnectedCallback();
    third.connectedCallback();
    const thirdReady = third.ready;
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(thirdErrors).toEqual([]);

    releaseMount();
    await expect(firstReady).rejects.toThrow("The editor was removed");
    await thirdReady;
    expect(firstErrors).toEqual([]);
    expect(firstReadyEvents).toEqual([]);
    expect(destroyed).toBe(destroyedBefore + 1);
    expect(await third.save("smiles")).toBe("smiles:tab-1:CCO");
    await disconnect(third);

    // 3. Cold replacement cleans up properly when the disconnected element's pending mount rejects.
    entered = new Promise<void>((resolve) => (enteredMount = resolve));
    gated = true;
    const failing = new ReshikiEditor();
    const replacement = new ReshikiEditor();
    const failingErrors: string[] = [];
    failing.addEventListener("error", (event) => failingErrors.push((event as ErrorEvent).message));
    failing.connectedCallback();
    const failingReady = failing.ready;
    await entered;

    (failing as unknown as Element).isConnected = false;
    failing.disconnectedCallback();
    replacement.connectedCallback();
    const replacementReady = replacement.ready;
    await new Promise((resolve) => setTimeout(resolve, 0));

    failMount(new Error("mount boom"));
    await expect(failingReady).rejects.toThrow("mount boom");
    await replacementReady;
    expect(failingErrors).toEqual([]);
    await disconnect(replacement);

    // 4. Same-tick replacement before mount() starts suppresses stale error on the removed element.
    const removedBeforeMount = new ReshikiEditor();
    const next = new ReshikiEditor();
    const removedErrors: string[] = [];
    removedBeforeMount.addEventListener("error", (event) =>
      removedErrors.push((event as ErrorEvent).message),
    );
    removedBeforeMount.connectedCallback();
    const removedReady = removedBeforeMount.ready;
    (removedBeforeMount as unknown as Element).isConnected = false;
    removedBeforeMount.disconnectedCallback();
    next.connectedCallback();
    await expect(removedReady).rejects.toThrow("The editor was removed");
    await next.ready;
    expect(removedErrors).toEqual([]);
    await disconnect(next);
  } finally {
    mountGate = undefined;
    await disconnect(first);
    await disconnect(second);
    await disconnect(third);
  }
});

test("<reshiki-editor> allows retry after a failed initial fetch via same src, disconnect/reconnect, or removing src", async () => {
  const fetched = globalThis.fetch;
  let flakyReady = false;
  globalThis.fetch = (async (src: string) =>
    flakyReady
      ? new Response(`ok:${src}`)
      : new Response("", { status: 503 })) as unknown as typeof fetch;
  const element = new ReshikiEditor();
  const host = element as unknown as Element;
  const errors: string[] = [];
  element.addEventListener("error", (event) => errors.push((event as ErrorEvent).message));
  try {
    // 1. Retry by re-setting the same src attribute after transient failure.
    host.attributes.src = "flaky.mol";
    element.connectedCallback();
    await expect(element.ready).rejects.toThrow("HTTP 503");
    flakyReady = true;
    element.attributeChangedCallback("src", "flaky.mol", "flaky.mol");
    await new Promise((resolve) => setTimeout(resolve, 0));
    await element.ready;
    expect(errors).toEqual(["Could not load flaky.mol: HTTP 503"]);
    await disconnect(element);

    // 2. Retry by disconnecting and reconnecting after transient failure.
    flakyReady = false;
    host.isConnected = true;
    host.attributes.src = "flaky2.mol";
    element.connectedCallback();
    await expect(element.ready).rejects.toThrow("HTTP 503");
    await disconnect(element);
    flakyReady = true;
    host.isConnected = true;
    element.connectedCallback();
    await element.ready;
    await disconnect(element);

    // 3. Retry by removing src after initial failure to mount a blank editor.
    flakyReady = false;
    host.isConnected = true;
    host.attributes.src = "missing.mol";
    element.connectedCallback();
    await expect(element.ready).rejects.toThrow("HTTP 503");
    delete host.attributes.src;
    element.attributeChangedCallback("src", "missing.mol", null);
    await new Promise((resolve) => setTimeout(resolve, 0));
    await element.ready;
  } finally {
    await disconnect(element);
    globalThis.fetch = fetched;
  }
});

test("<reshiki-editor> aborts an in-flight reload during parse on src removal, beforeload veto, HTTP failure, supersession, and disconnect", async () => {
  const fetched = globalThis.fetch;
  const fetchAnswers: Record<string, (response: Response) => void> = {};
  const slowFetches = new Set<string>(["slow-b.mol"]);
  globalThis.fetch = ((src: string, init?: RequestInit) => {
    if (src === "missing.mol") {
      return Promise.resolve(new Response("", { status: 404 }));
    }
    if (slowFetches.has(src)) {
      return new Promise<Response>((resolve, reject) => {
        fetchAnswers[src] = resolve;
        init?.signal?.addEventListener("abort", () => {
          reject(init.signal?.reason ?? new Error("aborted"));
        });
      });
    }
    return Promise.resolve(new Response(src));
  }) as unknown as typeof fetch;

  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));
  const decoder = new TextDecoder();
  const committed: string[] = [];
  const errors: string[] = [];
  const gates: {
    resolve: () => void;
    reject: (error: Error) => void;
    signal?: AbortSignal;
    label: string;
  }[] = [];

  loadGate = (signal?: AbortSignal) => {
    const label = decoder.decode(imported.at(-1)?.data);
    return new Promise<void>((resolve, reject) => {
      gates.push({
        label,
        signal,
        resolve: () => {
          if (!signal?.aborted) committed.push(label);
          resolve();
        },
        reject,
      });
    });
  };

  const element = new ReshikiEditor();
  const host = element as unknown as Element;
  element.addEventListener("error", (event) => errors.push((event as ErrorEvent).message));
  try {
    element.connectedCallback();
    await element.ready;
    imported.length = 0;

    // 1. Removing src while A is in gated parse aborts A immediately; A neither commits nor reports stale errors.
    await changeSrc(element, "a-removed.mol");
    expect(gates).toHaveLength(1);
    const gate1 = gates.shift()!;
    expect(gate1.signal).toBeInstanceOf(AbortSignal);
    expect(gate1.signal?.aborted).toBe(false);
    let aborted1 = 0;
    gate1.signal?.addEventListener("abort", () => (aborted1 += 1));
    delete host.attributes.src;
    element.attributeChangedCallback("src", "a-removed.mol", null);
    expect(gate1.signal?.aborted).toBe(true);
    expect(aborted1).toBe(1);
    gate1.reject(new Error("stale parse failure after removal"));
    await settle();
    expect(committed).toEqual([]);
    expect(errors).toEqual([]);

    // 2. Changing src to B and vetoing B via beforeload while A is in gated parse aborts A silently.
    await changeSrc(element, "a-vetoed.mol");
    expect(gates).toHaveLength(1);
    const gate2 = gates.shift()!;
    expect(gate2.signal?.aborted).toBe(false);
    const veto = (event: Event) => event.preventDefault();
    element.addEventListener("beforeload", veto);
    host.attributes.src = "b-vetoed.mol";
    element.attributeChangedCallback("src", "a-vetoed.mol", "b-vetoed.mol");
    expect(gate2.signal?.aborted).toBe(true);
    await settle();
    element.removeEventListener("beforeload", veto);
    gate2.resolve();
    await settle();
    expect(committed).toEqual([]);
    expect(errors).toEqual([]);

    // 3. Changing src to HTTP 404 B while A is in gated parse aborts A silently and reports only B's 404.
    await changeSrc(element, "a-http.mol");
    expect(gates).toHaveLength(1);
    const gate3 = gates.shift()!;
    host.attributes.src = "missing.mol";
    element.attributeChangedCallback("src", "a-http.mol", "missing.mol");
    expect(gate3.signal?.aborted).toBe(true);
    await settle();
    gate3.reject(new Error("stale parse failure before 404"));
    await settle();
    expect(committed).toEqual([]);
    expect(errors).toEqual(["Could not load missing.mol: HTTP 404"]);
    errors.length = 0;

    // 4. Changing src to slow-fetching B while A is in gated parse aborts A immediately,
    // keeps A's cleanup from clobbering B's controller, and lets B commit (and be superseded cleanly).
    await changeSrc(element, "a-slow.mol");
    expect(gates).toHaveLength(1);
    const gate4 = gates.shift()!;
    host.attributes.src = "slow-b.mol";
    element.attributeChangedCallback("src", "a-slow.mol", "slow-b.mol");
    expect(gate4.signal?.aborted).toBe(true);
    await settle();
    gate4.resolve();
    await settle();
    expect(committed).toEqual([]);
    expect(errors).toEqual([]);

    fetchAnswers["slow-b.mol"](new Response("slow-b.mol"));
    await settle();
    expect(gates).toHaveLength(1);
    const gateB = gates.shift()!;
    expect(gateB.label).toBe("slow-b.mol");
    expect(gateB.signal?.aborted).toBe(false);
    // Superseding slow-b.mol with c.mol still aborts slow-b.mol (proving A's finally did not clear B's controller).
    host.attributes.src = "c-final.mol";
    element.attributeChangedCallback("src", "slow-b.mol", "c-final.mol");
    expect(gateB.signal?.aborted).toBe(true);
    gateB.reject(new Error("stale slow-b parse error"));
    await settle();
    expect(gates).toHaveLength(1);
    const gateC = gates.shift()!;
    expect(gateC.label).toBe("c-final.mol");
    expect(gateC.signal?.aborted).toBe(false);
    gateC.resolve();
    await settle();
    expect(committed).toEqual(["c-final.mol"]);
    expect(errors).toEqual([]);

    // 5. Real disconnect while a reload is in gated parse aborts it silently.
    await changeSrc(element, "a-disconnect.mol");
    expect(gates).toHaveLength(1);
    const gateD = gates.shift()!;
    expect(gateD.signal?.aborted).toBe(false);
    await disconnect(element);
    expect(gateD.signal?.aborted).toBe(true);
    gateD.reject(new Error("stale disconnect parse error"));
    await settle();
    expect(committed).toEqual(["c-final.mol"]);
    expect(errors).toEqual([]);

    // 6. A non-superseded parse error still reports via the element's error event.
    host.isConnected = true;
    delete host.attributes.src;
    element.connectedCallback();
    await element.ready;
    await changeSrc(element, "bad-current.mol");
    expect(gates).toHaveLength(1);
    const gateBad = gates.shift()!;
    expect(gateBad.signal?.aborted).toBe(false);
    gateBad.reject(new Error("Unreadable drawing"));
    await settle();
    expect(errors).toEqual(["Unreadable drawing"]);
  } finally {
    loadGate = undefined;
    await disconnect(element);
    globalThis.fetch = fetched;
  }
});

test("<reshiki-editor> aborts a stalled custom font fetch on replacement without blocking the new element", async () => {
  const fetched = globalThis.fetch;
  const mountsBefore = mounts;
  let fontSignal: AbortSignal | undefined;
  let fontRequested!: () => void;
  const requested = new Promise<void>((resolve) => (fontRequested = resolve));
  let releaseFont: ((response: Response) => void) | undefined;
  globalThis.fetch = ((input: string | URL | Request, init?: RequestInit) => {
    if (String(input) === "https://example.test/stalled.ttf") {
      fontSignal = init?.signal ?? undefined;
      fontRequested();
      return new Promise<Response>((resolve) => {
        releaseFont = resolve;
      });
    }
    return Promise.reject(new Error(`Unexpected fetch ${input}`));
  }) as unknown as typeof fetch;

  const first = new ReshikiEditor();
  const next = new ReshikiEditor();
  const firstErrors: string[] = [];
  const firstReadyEvents: number[] = [];
  const nextErrors: string[] = [];
  first.addEventListener("error", (event) => firstErrors.push((event as ErrorEvent).message));
  first.addEventListener("ready", () => firstReadyEvents.push(1));
  next.addEventListener("error", (event) => nextErrors.push((event as ErrorEvent).message));
  (first as unknown as Element).attributes.fonts = "https://example.test/stalled.ttf";
  (first as unknown as Element).attributes["cjk-font"] = "false";
  (next as unknown as Element).attributes["cjk-font"] = "false";

  try {
    first.connectedCallback();
    const firstReady = first.ready;
    await requested;
    expect(fontSignal?.aborted).toBe(false);
    expect(mounts).toBe(mountsBefore);

    // Replace with a font-free element before the stalled font fetch settles.
    (first as unknown as Element).isConnected = false;
    first.disconnectedCallback();
    next.connectedCallback();
    const nextReady = next.ready;

    await expect(firstReady).rejects.toThrow("The editor was removed");
    expect(fontSignal?.aborted).toBe(true);
    await nextReady;
    expect(mounts).toBe(mountsBefore + 1);
    expect(await next.save("smiles")).toBe("smiles:tab-1:CCO");

    // A late font response arriving after abort must neither mount nor report errors.
    releaseFont?.(new Response(new Uint8Array([1, 2, 3]), { status: 200 }));
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(mounts).toBe(mountsBefore + 1);
    expect(firstErrors).toEqual([]);
    expect(firstReadyEvents).toEqual([]);
    expect(nextErrors).toEqual([]);
    expect(await next.save("smiles")).toBe("smiles:tab-1:CCO");
  } finally {
    releaseFont?.(new Response(new Uint8Array(), { status: 200 }));
    await disconnect(next);
    globalThis.fetch = fetched;
  }
});

test("<reshiki-editor> supports optional xtb property, same-provider no-op, sync swap, slow-mount abort and teardown", async () => {
  setXtbCalls.length = 0;
  imported.length = 0;
  const calcCalls: unknown[][] = [];
  const jobSignals: AbortSignal[] = [];
  const calcSignals: AbortSignal[] = [];
  let releaseJob: ((bytes: Uint8Array) => void) | undefined;
  let releaseCalc: ((value: unknown) => void) | undefined;
  const sample = {
    energy: -5.25,
    positions: [[0, 0, 0]],
    numbers: [6],
    gradient: [[0, 0, 0]],
    converged: true,
    steps: 2,
  };
  const makeProvider = (label: string) => ({
    runJob(req: Uint8Array, { signal }: { signal: AbortSignal }) {
      jobSignals.push(signal);
      if (req[0] === 9) return new Promise<Uint8Array>((resolve) => (releaseJob = resolve));
      return Promise.resolve(new Uint8Array([...req, label.charCodeAt(0)]));
    },
    calculate(input: { rsk: string }, opts?: Record<string, unknown>) {
      const { signal, ...rest } = opts ?? {};
      expect(signal).toBeInstanceOf(AbortSignal);
      calcSignals.push(signal as AbortSignal);
      calcCalls.push([label, input, rest]);
      if (rest.maxSteps === 99) return new Promise((resolve) => (releaseCalc = resolve)) as never;
      return Promise.resolve(sample);
    },
  });

  // Live mount: no xtb leaves setXtb untouched; late assignment works; re-assigning same provider is a no-op.
  const plain = new ReshikiEditor();
  try {
    plain.connectedCallback();
    await plain.ready;
    expect(setXtbCalls).toEqual([]);
    await expect(plain.calculate()).rejects.toThrow("No xTB provider");

    const providerA = makeProvider("A");
    plain.xtb = providerA;
    expect(setXtbCalls).toHaveLength(1);
    expect(await plain.calculate({ method: "gfnff", document: "tab-2" })).toEqual(sample);
    expect(calcCalls).toEqual([["A", { rsk: "rsk:tab-2:c1ccccc1" }, { method: "gfnff" }]]);
    expect(imported).toEqual([]);

    // Re-assigning the same provider while panel job & calculate() are active must NOT re-wire or abort.
    const keptJob = wasmCallbacks.xtb!(new Uint8Array([9]), new AbortController().signal);
    const keptCalc = plain.calculate({ optimize: true, maxSteps: 99 });
    await new Promise((resolve) => setTimeout(resolve, 0));
    plain.xtb = providerA;
    expect(setXtbCalls).toHaveLength(1);
    expect(jobSignals.at(-1)?.aborted).toBe(false);
    expect(calcSignals.at(-1)?.aborted).toBe(false);
    releaseJob?.(new Uint8Array([7]));
    releaseCalc?.(sample);
    expect(await keptJob).toEqual(new Uint8Array([7]));
    expect(await keptCalc).toEqual(sample);

    // Synchronous provider swap after ready aborts in-flight calculate() and never dispatches to B.
    const providerB = makeProvider("B");
    calcCalls.length = 0;
    const swapped = plain.calculate({ method: "gfn2" }).catch((e) => e);
    plain.xtb = providerB;
    expect((await swapped).message).toContain("provider changed");
    expect(calcCalls).toEqual([]);

    // Clearing via null aborts active panel job and calculate() (no external signal) and clears setXtb.
    const clearedJob = wasmCallbacks.xtb!(new Uint8Array([9]), new AbortController().signal).catch(
      (e) => e,
    );
    const clearedCalc = plain.calculate({ optimize: true, maxSteps: 99 }).catch((e) => e);
    await new Promise((resolve) => setTimeout(resolve, 0));
    plain.xtb = null;
    expect(plain.xtb).toBeUndefined();
    expect(jobSignals.at(-1)?.aborted).toBe(true);
    expect(calcSignals.at(-1)?.aborted).toBe(true);
    expect(setXtbCalls.at(-1)).toBeUndefined();
    expect((await clearedJob).message).toContain("provider changed");
    expect((await clearedCalc).message).toContain("provider changed");
    // Clearing again when already undefined is a no-op.
    const countAfterClear = setXtbCalls.length;
    plain.xtb = undefined;
    expect(setXtbCalls.length).toBe(countAfterClear);
  } finally {
    await disconnect(plain);
  }

  // Slow mount: caller abort and provider swap reject immediately without waiting for ready; same-provider re-assign is a no-op.
  calcCalls.length = 0;
  let releaseSlowMount: (() => void) | undefined;
  mountGate = () => new Promise<void>((resolve) => (releaseSlowMount = resolve));
  const slow = new ReshikiEditor();
  const slowA = makeProvider("A");
  slow.xtb = slowA;
  try {
    slow.connectedCallback();
    const abortCtrl = new AbortController();
    const aborted = slow.calculate({ signal: abortCtrl.signal }).catch((e) => e);
    abortCtrl.abort(new Error("canceled before mount"));
    expect((await aborted).message).toBe("canceled before mount");

    const reusedOpts = { document: "tab-2", optimize: true };
    const keptPending = slow.calculate(reusedOpts);
    reusedOpts.document = "tab-1";
    reusedOpts.optimize = false;
    slow.xtb = slowA; // same provider: must not abort keptPending
    releaseSlowMount?.();
    mountGate = undefined;
    expect(await keptPending).toEqual(sample);
    expect(calcCalls).toEqual([["A", { rsk: "rsk:tab-2:c1ccccc1" }, { optimize: true }]]);
  } finally {
    mountGate = undefined;
    releaseSlowMount?.();
    await disconnect(slow);
  }

  // Slow mount provider swap cancels pending calculate() immediately and never dispatches to B.
  calcCalls.length = 0;
  mountGate = () => new Promise<void>((resolve) => (releaseSlowMount = resolve));
  const swapping = new ReshikiEditor();
  swapping.xtb = makeProvider("A");
  try {
    swapping.connectedCallback();
    const canceled = swapping.calculate({ method: "gfn2" }).catch((e) => e);
    swapping.xtb = makeProvider("B");
    expect((await canceled).message).toContain("provider changed");
    releaseSlowMount?.();
    mountGate = undefined;
    await swapping.ready;
    expect(calcCalls).toEqual([]);
  } finally {
    mountGate = undefined;
    releaseSlowMount?.();
    await disconnect(swapping);
  }

  // Pre-upgrade own-property promotion and disconnect/reconnect preservation.
  setXtbCalls.length = 0;
  const upgraded = new ReshikiEditor();
  expect(() => {
    upgraded.xtb = {} as never;
  }).toThrow(TypeError);
  const pre = makeProvider("P");
  Object.defineProperty(upgraded, "xtb", { value: pre, configurable: true, writable: true });
  try {
    upgraded.connectedCallback();
    await upgraded.ready;
    expect(upgraded.xtb).toBe(pre);
    expect(setXtbCalls).toHaveLength(1);
  } finally {
    await disconnect(upgraded);
  }
  expect(setXtbCalls.at(-1)).toBeUndefined();
  expect(upgraded.xtb).toBe(pre);
});

// Keep this test last because editor.js latches fatal wasm crash at module scope.
test("<reshiki-editor> relays fatal crash via ErrorEvent 'crash' distinct from 'error' and rejects post-crash calls", async () => {
  const element = new ReshikiEditor();
  const errors: ErrorEvent[] = [];
  const crashes: ErrorEvent[] = [];
  element.addEventListener("error", (event) => errors.push(event as ErrorEvent));
  element.addEventListener("crash", (event) => crashes.push(event as ErrorEvent));
  try {
    element.connectedCallback();
    await element.ready;

    wasmCallbacks.crash?.("renderer panicked");
    wasmCallbacks.crash?.("second panic");
    expect(errors).toEqual([]);
    expect(crashes).toHaveLength(1);
    expect(crashes[0]).toBeInstanceOf(ErrorEvent);
    expect(crashes[0].type).toBe("crash");
    expect(crashes[0].error).toBeInstanceOf(Error);
    expect(crashes[0].error.name).toBe("ReshikiCrashError");
    expect(crashes[0].message).toContain("renderer panicked");

    await expect(element.save("rsk")).rejects.toThrow("renderer panicked");
    await expect(element.documents()).rejects.toThrow("renderer panicked");
  } finally {
    await disconnect(element);
  }
});
