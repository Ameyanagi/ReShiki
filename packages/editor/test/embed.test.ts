// embed() with just enough of a page to create its frame and exchange
// messages, without starting the editor itself.
import { expect, test } from "bun:test";
import { readFile } from "node:fs/promises";

interface FrameCall {
  id: number;
  method: string;
  args: unknown[];
}
interface FrameEvent {
  source: unknown;
  origin: string;
  data: unknown;
}
const listeners = new Set<(event: FrameEvent) => void>();
const unload = new Set<(event: Event) => void>();
const makeFrame = () => ({
  src: "",
  srcdoc: "",
  title: "",
  style: {},
  removed: 0,
  focused: [] as unknown[][],
  focus(...args: unknown[]) {
    this.focused.push(args);
  },
  remove() {
    this.removed += 1;
  },
  contentWindow: { postMessage(_message: unknown, _origin: string) {} },
});
let frame = makeFrame();
Object.assign(globalThis, {
  location: { href: "https://example.test/app/" },
  document: {
    createElement: () => (frame = makeFrame()),
  },
  addEventListener: (kind: string, listener: (event: FrameEvent & Event) => void) =>
    (kind === "beforeunload" ? unload : listeners).add(listener),
  removeEventListener: (kind: string, listener: (event: FrameEvent & Event) => void) =>
    (kind === "beforeunload" ? unload : listeners).delete(listener),
});
const { embed } = await import("../src/embed.js");
const host = { append() {} } as unknown as HTMLElement;
const frameOrigin = (current = frame) =>
  current.src ? new URL(current.src).origin : new URL(location.href).origin;
const unescapeAttr = (value: string) =>
  value
    .replaceAll("&gt;", ">")
    .replaceAll("&lt;", "<")
    .replaceAll("&quot;", '"')
    .replaceAll("&amp;", "&");
const runtimeAttrs = (srcdoc: string) => {
  const match = /<script\b([^>]*)><\/script>/.exec(srcdoc);
  if (!match) throw new Error(`Missing runtime script tag in srcdoc: ${srcdoc}`);
  const attrs: Record<string, string> = {};
  for (const [, key, value] of match[1].matchAll(/([a-z-]+)="([^"]*)"/g)) {
    attrs[key] = unescapeAttr(value);
  }
  return attrs;
};
const receive = (data: unknown) => {
  const event = {
    source: frame.contentWindow,
    origin: frameOrigin(),
    data,
  };
  listeners.forEach((listener) => listener(event));
};

test("load forwards import warnings from the frame", async () => {
  const editor = embed(host);
  const result = { warnings: ["First import warning", "Second import warning"] };
  frame.contentWindow.postMessage = (message, origin) => {
    expect(origin).toBe(frameOrigin());
    expect(message.method).toBe("load");
    expect(message.args).toEqual(["CCO", "smiles"]);
    receive({ id: message.id, result });
  };
  receive({ event: "ready" });
  try {
    expect(await editor.load("CCO", "smiles")).toEqual(result);
  } finally {
    editor.destroy();
  }
  expect(listeners.size).toBe(0);
});

test("destroy before the frame starts settles waiting calls", async () => {
  const editor = embed(host);
  const saving = editor.save();
  editor.destroy();
  await expect(saving).rejects.toThrow("The editor was removed");
  await expect(editor.ready).rejects.toThrow("The editor was removed");
  await expect(editor.load("C", "smiles")).rejects.toThrow("The editor was removed");
  expect(listeners.size).toBe(0);
});

test("a frame that never starts rejects waiting calls and detaches late messages", async () => {
  const seen: string[] = [];
  const errors: string[] = [];
  let saveCalled = false;
  let openCalled = false;
  const editor = embed(host, {
    timeout: 10,
    onChange: () => seen.push("change"),
    onDirtyChange: (value) => seen.push(`dirty:${value}`),
    onTitleChange: (title) => seen.push(`title:${title}`),
    onTabChange: (id) => seen.push(`tab:${id}`),
    onError: (error) => errors.push(error.message),
    onSave: () => {
      saveCalled = true;
      return true;
    },
    onOpen: () => {
      openCalled = true;
      return null;
    },
  });
  const timedOutFrame = frame;
  const saving = editor.save();
  await expect(saving).rejects.toThrow("The editor frame did not start");
  await expect(editor.ready).rejects.toThrow("The editor frame did not start");
  expect(listeners.size).toBe(0);
  expect(timedOutFrame.removed).toBe(1);

  // Late messages after timeout must neither update isDirty() nor fire callbacks.
  receive({
    event: "ready",
    dirty: true,
    documents: true,
    markSaved: true,
    name: true,
    hooks: { save: true, open: true },
  });
  receive({ event: "dirty", dirty: true });
  receive({
    event: "change",
    dirty: true,
    detail: { source: "user", revision: "1", document: "tab-1" },
  });
  receive({ event: "tab", id: "tab-2", dirty: true });
  receive({ event: "title", title: "Late" });
  receive({ event: "fonterror", error: "late font" });
  receive({
    hook: "save",
    hookId: 1,
    format: "rsk",
    bytes: new Uint8Array([1]),
    details: { saveAs: false, name: "a.rsk", document: "tab-1", revision: "1" },
  });
  receive({ hook: "open", hookId: 2 });
  expect(editor.isDirty()).toBe(false);
  expect(seen).toEqual([]);
  expect(errors).toEqual([]);
  expect(saveCalled).toBe(false);
  expect(openCalled).toBe(false);
  editor.destroy();
  expect(listeners.size).toBe(0);
});

test("rejected frame error event detaches listener and ignores late messages", async () => {
  const seen: string[] = [];
  const editor = embed(host, {
    onChange: () => seen.push("change"),
    onDirtyChange: (value) => seen.push(`dirty:${value}`),
    onTitleChange: (title) => seen.push(`title:${title}`),
    onTabChange: (id) => seen.push(`tab:${id}`),
  });
  const failedFrame = frame;
  receive({ event: "error", error: "WebGPU unavailable" });
  await expect(editor.ready).rejects.toThrow("WebGPU unavailable");
  expect(listeners.size).toBe(0);
  expect(failedFrame.removed).toBe(1);

  receive({ event: "ready", dirty: true, documents: true, markSaved: true, name: true });
  receive({ event: "dirty", dirty: true });
  receive({ event: "change", dirty: true });
  receive({ event: "tab", id: "tab-2", dirty: true });
  receive({ event: "title", title: "Late" });
  expect(editor.isDirty()).toBe(false);
  expect(seen).toEqual([]);
  await expect(editor.save()).rejects.toThrow("WebGPU unavailable");
  editor.destroy();
});

test("the frame gets the page's fonts as full URLs in both default srcdoc and explicit frameUrl", () => {
  const fontsFromSrcdoc = () =>
    JSON.parse(
      new URLSearchParams(runtimeAttrs(frame.srcdoc)["data-options"]).get("fonts") ?? "null",
    );
  embed(host, { fonts: ["fonts/a.ttf"], cjkFont: "/jp.otf" }).destroy();
  expect(frame.src).toBe("");
  expect(fontsFromSrcdoc()).toEqual({
    fonts: ["https://example.test/app/fonts/a.ttf"],
    cjkFont: "https://example.test/jp.otf",
  });
  embed(host, { cjkFont: false }).destroy();
  expect(fontsFromSrcdoc()).toEqual({ fonts: [], cjkFont: false });
  embed(host).destroy();
  expect(fontsFromSrcdoc()).toBeNull();

  const fontsFromUrl = () => JSON.parse(new URL(frame.src).searchParams.get("fonts") ?? "null");
  embed(host, {
    frameUrl: "https://frames.test/frame.html",
    fonts: ["fonts/a.ttf"],
    cjkFont: "/jp.otf",
  }).destroy();
  expect(frame.srcdoc).toBe("");
  expect(fontsFromUrl()).toEqual({
    fonts: ["https://example.test/app/fonts/a.ttf"],
    cjkFont: "https://example.test/jp.otf",
  });
});

test("dirty state starts from ready and follows the frame", () => {
  const seen: boolean[] = [];
  const editor = embed(host, { onDirtyChange: (dirty) => seen.push(dirty) });
  expect(editor.isDirty()).toBe(false);
  receive({ event: "ready", dirty: true });
  expect(editor.isDirty()).toBe(true);
  receive({ event: "dirty", dirty: true });
  receive({ event: "dirty", dirty: false });
  expect(editor.isDirty()).toBe(false);
  expect(seen).toEqual([true, false]);
  editor.destroy();
});

test("a clean ready reports nothing", () => {
  const seen: boolean[] = [];
  const editor = embed(host, { onDirtyChange: (dirty) => seen.push(dirty) });
  receive({ event: "ready" });
  expect(editor.isDirty()).toBe(false);
  expect(seen).toEqual([]);
  editor.destroy();
});

test("dirty and title listeners stop when asked, independent of change", () => {
  const dirty: boolean[] = [];
  const titles: string[] = [];
  let changes = 0;
  const editor = embed(host, { onTitleChange: (title) => titles.push(`option ${title}`) });
  editor.onChange(() => changes++);
  const stopDirty = editor.onDirtyChange((value) => dirty.push(value));
  const stopTitle = editor.onTitleChange((title) => titles.push(title));
  receive({ event: "ready", dirty: false, documents: true });
  receive({ event: "dirty", dirty: true });
  receive({ event: "title", title: "Untitled • — ReShiki" });
  expect(changes).toBe(0);
  receive({ event: "change" });
  expect(changes).toBe(1);
  stopDirty();
  stopTitle();
  receive({ event: "dirty", dirty: false });
  receive({ event: "title", title: "Untitled — ReShiki" });
  expect(dirty).toEqual([true]);
  expect(titles).toEqual([
    "option Untitled • — ReShiki",
    "Untitled • — ReShiki",
    "option Untitled — ReShiki",
  ]);
  expect(editor.isDirty()).toBe(false);
  editor.destroy();
});

test("dirty and title messages from another window or origin are ignored", () => {
  const seen: unknown[] = [];
  const editor = embed(host, {
    onDirtyChange: (dirty) => seen.push(dirty),
    onTitleChange: (title) => seen.push(title),
  });
  receive({ event: "ready", dirty: false, documents: true });
  const send = (source: unknown, origin: string) => {
    for (const data of [
      { event: "dirty", dirty: true },
      { event: "title", title: "Forged" },
    ]) {
      listeners.forEach((listener) => listener({ source, origin, data }));
    }
  };
  send({}, frameOrigin());
  send(frame.contentWindow, "https://evil.test");
  expect(editor.isDirty()).toBe(false);
  expect(seen).toEqual([]);
  editor.destroy();
});

test("destroy clears dirty state and its listeners", () => {
  const seen: unknown[] = [];
  const editor = embed(host);
  editor.onDirtyChange((dirty) => seen.push(dirty));
  editor.onTitleChange((title) => seen.push(title));
  editor.onTabChange((id) => seen.push(id));
  receive({ event: "ready", dirty: true });
  editor.destroy();
  expect(editor.isDirty()).toBe(false);
  receive({ event: "dirty", dirty: false });
  receive({ event: "title", title: "Late" });
  receive({ event: "tab", id: "tab-2" });
  expect(seen).toEqual([true]);
  expect(listeners.size).toBe(0);
});

test("pre-ready dirty and change keep isDirty() false until ready snapshot", () => {
  const dirtySeen: boolean[] = [];
  const changeDirty: boolean[] = [];
  let editor = embed(host, {
    onDirtyChange: (dirty) => dirtySeen.push(dirty),
    onChange: () => changeDirty.push(editor.isDirty()),
  });
  receive({ event: "dirty", dirty: true });
  receive({ event: "change", dirty: true });
  expect(editor.isDirty()).toBe(false);
  expect(dirtySeen).toEqual([]);
  expect(changeDirty).toEqual([false]);
  receive({ event: "ready", dirty: false, documents: true });
  expect(editor.isDirty()).toBe(false);
  expect(dirtySeen).toEqual([]);
  editor.destroy();

  dirtySeen.length = 0;
  editor = embed(host, { onDirtyChange: (dirty) => dirtySeen.push(dirty) });
  receive({ event: "dirty", dirty: true });
  expect(editor.isDirty()).toBe(false);
  expect(dirtySeen).toEqual([]);
  receive({ event: "ready", dirty: true });
  expect(editor.isDirty()).toBe(true);
  expect(dirtySeen).toEqual([true]);
  editor.destroy();
});

test("edit and undo expose updated isDirty() during onChange with one dirty report per transition", () => {
  const log: string[] = [];
  const dirtySeen: boolean[] = [];
  const editor = embed(host, {
    onChange: () => log.push(`change:${editor.isDirty()}`),
    onDirtyChange: (dirty) => {
      dirtySeen.push(dirty);
      log.push(`dirty:${dirty}`);
    },
  });
  receive({ event: "ready", dirty: false, documents: true });

  // Edit: clean -> dirty, then follow-up dirty message from Rust.
  receive({ event: "change", dirty: true });
  receive({ event: "dirty", dirty: true });
  // Second edit while already dirty.
  receive({ event: "change", dirty: true });
  // Undo back to clean, then follow-up dirty message from Rust.
  receive({ event: "change", dirty: false });
  receive({ event: "dirty", dirty: false });

  expect(editor.isDirty()).toBe(false);
  expect(dirtySeen).toEqual([true, false]);
  expect(log).toEqual(["change:true", "dirty:true", "change:true", "change:false", "dirty:false"]);
  editor.destroy();
});

test("throwing or destroying change listener keeps event handling safe", () => {
  const originalError = console.error;
  const logged: unknown[] = [];
  console.error = (...args: unknown[]) => logged.push(args);
  try {
    const seen: string[] = [];
    const editor = embed(host, {
      onChange: () => {
        throw new Error("boom");
      },
      onDirtyChange: (dirty) => seen.push(`dirty:${dirty}`),
    });
    editor.onChange(() => seen.push(`second:${editor.isDirty()}`));
    receive({ event: "ready", dirty: false, documents: true });
    receive({ event: "change", dirty: true });
    expect(seen).toEqual(["second:true", "dirty:true"]);
    expect(logged).toHaveLength(1);
    editor.destroy();

    const afterDestroy: string[] = [];
    const doomed = embed(host, {
      onChange: () => doomed.destroy(),
      onDirtyChange: (dirty) => afterDestroy.push(`dirty:${dirty}`),
    });
    doomed.onChange(() => afterDestroy.push("second"));
    receive({ event: "ready", dirty: false, documents: true });
    receive({ event: "change", dirty: true });
    expect(afterDestroy).toEqual([]);
  } finally {
    console.error = originalError;
  }
});

test("documents, onTabChange and targeted load/save/exportImage RPC preserve wire safety", async () => {
  const tabs: string[] = [];
  const calls: FrameCall[] = [];
  const editor = embed(host, { onTabChange: (id) => tabs.push(`opt:${id}`) });
  const stopTab = editor.onTabChange((id) => tabs.push(id));
  frame.contentWindow.postMessage = (message) => {
    calls.push(message);
    if (message.method === "documents") {
      receive({
        id: message.id,
        result: [{ id: "tab-1", title: "First", active: true, dirty: false }],
      });
    } else if (message.method === "load") {
      receive({ id: message.id, result: { warnings: [] } });
    } else if (message.method === "save") {
      receive({ id: message.id, result: "saved" });
    } else if (message.method === "exportImage") {
      receive({ id: message.id, result: new Uint8Array([1, 2, 3]) });
    }
  };
  receive({ event: "ready", dirty: false, documents: true });
  try {
    expect(await editor.documents()).toEqual([
      { id: "tab-1", title: "First", active: true, dirty: false },
    ]);
    await editor.load("CCO", "smiles", { document: "tab-1" });
    await editor.save("rsk");
    await editor.save("rsk", { document: "tab-2" });
    expect(await editor.exportImage("png", { document: "tab-2" })).toEqual(
      new Uint8Array([1, 2, 3]),
    );
    expect(calls.map(({ method, args }) => [method, args])).toEqual([
      ["documents", []],
      ["load", ["CCO", "smiles", { document: "tab-1" }]],
      ["save", ["rsk"]],
      ["save", ["rsk", { document: "tab-2" }]],
      ["exportImage", ["png", { document: "tab-2" }]],
    ]);

    await expect(
      editor.load("C", "smiles", { document: null as unknown as string }),
    ).rejects.toThrow(TypeError);
    await expect(editor.save("rsk", null as unknown as { document?: string })).rejects.toThrow(
      TypeError,
    );
    expect(calls).toHaveLength(5);

    receive({ event: "tab", id: "tab-2" });
    receive({ event: "tab", id: 123 });
    listeners.forEach((listener) =>
      listener({
        source: {},
        origin: frameOrigin(),
        data: { event: "tab", id: "bad" },
      }),
    );
    listeners.forEach((listener) =>
      listener({
        source: frame.contentWindow,
        origin: "https://evil.test",
        data: { event: "tab", id: "bad" },
      }),
    );
    stopTab();
    receive({ event: "tab", id: "tab-3" });
    expect(tabs).toEqual(["opt:tab-2", "tab-2", "opt:tab-3"]);
  } finally {
    editor.destroy();
  }
  await expect(editor.documents()).rejects.toThrow("The editor was removed");
});

test("legacy frames without document API reject documents() and targeted calls while permitting untargeted calls", async () => {
  for (const readyMessage of [
    { event: "ready" },
    { event: "ready", dirty: false },
    { event: "ready", dirty: false, documents: false },
  ]) {
    const calls: FrameCall[] = [];
    const editor = embed(host);
    frame.contentWindow.postMessage = (message, origin) => {
      expect(origin).toBe(frameOrigin());
      calls.push(message);
      if (message.method === "load") receive({ id: message.id, result: { warnings: [] } });
      else if (message.method === "save") receive({ id: message.id, result: "saved" });
      else if (message.method === "exportImage") receive({ id: message.id, result: "<svg/>" });
    };

    // Calls queued before ready wait for negotiation: unsupported ones reject
    // without posting, while untargeted legacy calls proceed.
    const queued = Promise.allSettled([
      editor.documents(),
      editor.load("CCO", "smiles", { document: "tab-1" }),
      editor.save("rsk"),
    ]);

    // Spoofed ready messages from another source or origin are ignored.
    listeners.forEach((listener) =>
      listener({
        source: {},
        origin: frameOrigin(),
        data: { event: "ready", dirty: false, documents: true },
      }),
    );
    listeners.forEach((listener) =>
      listener({
        source: frame.contentWindow,
        origin: "https://evil.test",
        data: { event: "ready", dirty: false, documents: true },
      }),
    );

    receive(readyMessage);
    // A duplicate ready message cannot upgrade capability after startup.
    receive({ event: "ready", dirty: true, documents: true });

    const [queuedDocuments, queuedTargetedLoad, queuedUntargetedSave] = await queued;
    expect(queuedDocuments.status).toBe("rejected");
    expect((queuedDocuments as PromiseRejectedResult).reason).toMatchObject({
      message: "The editor frame does not support the document API",
    });
    expect(queuedTargetedLoad.status).toBe("rejected");
    expect((queuedTargetedLoad as PromiseRejectedResult).reason).toMatchObject({
      message: "The editor frame does not support the document API",
    });
    expect(queuedUntargetedSave).toEqual({ status: "fulfilled", value: "saved" });
    expect(editor.isDirty()).toBe(false);

    // Post-ready documents() and targeted calls reject without posting.
    await expect(editor.documents()).rejects.toThrow(
      "The editor frame does not support the document API",
    );
    await expect(editor.load("CCC", "smiles", { document: "tab-1" })).rejects.toThrow(
      "The editor frame does not support the document API",
    );
    await expect(editor.load("CCC", "smiles", { document: "" })).rejects.toThrow(
      "The editor frame does not support the document API",
    );
    await expect(editor.save("rsk", { document: "tab-1" })).rejects.toThrow(
      "The editor frame does not support the document API",
    );
    await expect(editor.exportImage("svg", { document: "tab-1" })).rejects.toThrow(
      "The editor frame does not support the document API",
    );

    // Invalid option values still reject with TypeError.
    await expect(editor.save("rsk", null as unknown as { document?: string })).rejects.toThrow(
      TypeError,
    );
    await expect(editor.load("C", "smiles", { document: 42 as unknown as string })).rejects.toThrow(
      TypeError,
    );

    // Untargeted calls (including empty options) preserve legacy wire arity.
    expect(await editor.load("CCO", "smiles")).toEqual({ warnings: [] });
    expect(await editor.load("C", "smiles", {})).toEqual({ warnings: [] });
    expect(await editor.save("mol", { document: undefined })).toBe("saved");
    expect(await editor.exportImage("svg")).toBe("<svg/>");
    expect(calls.map(({ method, args }) => [method, args])).toEqual([
      ["save", ["rsk"]],
      ["load", ["CCO", "smiles"]],
      ["load", ["C", "smiles"]],
      ["save", ["mol"]],
      ["exportImage", ["svg"]],
    ]);

    editor.destroy();
    await expect(editor.documents()).rejects.toThrow("The editor was removed");
    await expect(editor.load("C", "smiles", { document: "tab-1" })).rejects.toThrow(
      "The editor was removed",
    );
    expect(listeners.size).toBe(0);
  }
});

// Observable callback order on tab switches matches mount(): onTabChange runs
// before onChange, followed by onDirtyChange on dirty transitions, and
// isDirty() already reflects the updated state inside every callback.
test("combined tab switch, edit and dirty order emits tab before change with updated isDirty() in each", () => {
  const log: string[] = [];
  const editor = embed(host, {
    onTabChange: (id) => log.push(`tab:${id}:dirty=${editor.isDirty()}`),
    onChange: () => log.push(`change:dirty=${editor.isDirty()}`),
    onDirtyChange: (dirty) => log.push(`dirty:${dirty}:dirty=${editor.isDirty()}`),
  });

  // Pre-ready tab/change/dirty events keep isDirty() false until ready.
  receive({ event: "tab", id: "tab-0", dirty: true });
  expect(editor.isDirty()).toBe(false);
  expect(log).toEqual(["tab:tab-0:dirty=false"]);
  log.length = 0;

  receive({ event: "ready", dirty: false, documents: true });

  // 1. Edit active tab (clean -> dirty).
  receive({ event: "change", dirty: true });
  receive({ event: "dirty", dirty: true });

  // 2. Switch to another tab while the editor remains dirty (tab -> change, no dirty flip).
  receive({ event: "tab", id: "tab-2", dirty: true });
  receive({ event: "change", dirty: true });

  // 3. Edit the newly active tab while already dirty (change only).
  receive({ event: "change", dirty: true });

  // 4. Close/discard dirty tab switching back to clean tab (tab -> change -> dirty false).
  receive({ event: "tab", id: "tab-1", dirty: false });
  receive({ event: "change", dirty: false });
  receive({ event: "dirty", dirty: false });

  // 5. Switch/open a dirty tab from clean state (tab -> change -> dirty true).
  receive({ event: "tab", id: "tab-3", dirty: true });
  receive({ event: "change", dirty: true });
  receive({ event: "dirty", dirty: true });

  expect(log).toEqual([
    "change:dirty=true",
    "dirty:true:dirty=true",
    "tab:tab-2:dirty=true",
    "change:dirty=true",
    "change:dirty=true",
    "tab:tab-1:dirty=false",
    "change:dirty=false",
    "dirty:false:dirty=false",
    "tab:tab-3:dirty=true",
    "change:dirty=true",
    "dirty:true:dirty=true",
  ]);
  expect(editor.isDirty()).toBe(true);
  editor.destroy();
  expect(editor.isDirty()).toBe(false);
  expect(listeners.size).toBe(0);
});

test("throwing or destroying tab listener keeps event handling safe", () => {
  const originalError = console.error;
  const logged: unknown[] = [];
  console.error = (...args: unknown[]) => logged.push(args);
  try {
    const seen: string[] = [];
    const editor = embed(host, {
      onTabChange: () => {
        throw new Error("tab boom");
      },
      onChange: () => seen.push(`change:${editor.isDirty()}`),
      onDirtyChange: (dirty) => seen.push(`dirty:${dirty}`),
    });
    editor.onTabChange((id) => seen.push(`second:${id}:${editor.isDirty()}`));
    receive({ event: "ready", dirty: false, documents: true });
    receive({ event: "tab", id: "tab-2", dirty: true });
    receive({ event: "change", dirty: true });
    receive({ event: "dirty", dirty: true });
    expect(seen).toEqual(["second:tab-2:true", "change:true", "dirty:true"]);
    expect(logged).toHaveLength(1);
    editor.destroy();

    const afterDestroy: string[] = [];
    const doomed = embed(host, {
      onTabChange: () => doomed.destroy(),
      onChange: () => afterDestroy.push("change"),
      onDirtyChange: (dirty) => afterDestroy.push(`dirty:${dirty}`),
    });
    doomed.onTabChange(() => afterDestroy.push("second"));
    receive({ event: "ready", dirty: false, documents: true });
    receive({ event: "tab", id: "tab-2", dirty: true });
    receive({ event: "change", dirty: true });
    receive({ event: "dirty", dirty: true });
    expect(afterDestroy).toEqual([]);
  } finally {
    console.error = originalError;
  }
});

test("embed() supports name, load options.name, markSaved, onChange detail and host hooks", async () => {
  expect(() => embed(host, { name: 123 as unknown as string })).toThrow(TypeError);
  expect(() => embed(host, { onSave: "bad" as unknown as () => boolean })).toThrow(TypeError);
  expect(() => embed(host, { onOpen: 1 as unknown as () => null })).toThrow(TypeError);

  // Stray hooks param on frameUrl is stripped unless the host opts in.
  const stripped = embed(host, { frameUrl: "https://frames.test/frame.html?hooks=save,open" });
  expect(new URL(frame.src).searchParams.get("hooks")).toBeNull();
  stripped.destroy();

  const calls: Record<string, unknown>[] = [];
  const changes: unknown[] = [];
  let saveResult: "true" | "false" | "undefined" | "throw" = "true";
  let openResult: "bytes" | "string" | "null" | "invalid" | "throw" = "bytes";
  const editor = embed(host, {
    frameUrl: "https://frames.test/frame.html",
    name: "aspirin.rsk",
    onChange: (detail) => changes.push(detail),
    onSave: async (format, bytes, details) => {
      if (saveResult === "throw") throw new Error("save rejected");
      if (saveResult === "undefined") return undefined as unknown as boolean;
      expect(format).toBe("rsk");
      expect(bytes).toBeInstanceOf(Uint8Array);
      expect(details.document).toBe("tab-1");
      return saveResult === "true";
    },
    onOpen: async () => {
      if (openResult === "null") return null;
      if (openResult === "invalid") return { format: "rsk" } as unknown as { data: string };
      if (openResult === "throw") throw new Error("open rejected");
      if (openResult === "string") return { data: "CCO", name: "ethanol.smi" };
      return { data: new Uint8Array([4, 5]), format: "rsk", name: "opened.rsk" };
    },
  });
  const url = new URL(frame.src);
  expect(url.searchParams.get("name")).toBe("aspirin.rsk");
  expect(url.searchParams.get("hooks")).toBe("save,open");

  frame.contentWindow.postMessage = (message: unknown, origin: string) => {
    expect(origin).toBe("https://frames.test");
    const msg = message as Record<string, unknown>;
    calls.push(msg);
    if (msg.method === "documents") {
      receive({
        id: msg.id,
        result: [{ id: "tab-1", title: "aspirin", active: true, dirty: true, revision: "rev-3" }],
      });
    } else if (msg.method === "load") {
      receive({ id: msg.id, result: { warnings: [] } });
    } else if (msg.method === "markSaved") {
      receive({ id: msg.id, result: undefined });
    }
  };

  // Pre-ready hook requests are ignored.
  receive({ hook: "open", hookId: 99 });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(calls).toEqual([]);

  receive({
    event: "ready",
    dirty: false,
    documents: true,
    markSaved: true,
    name: true,
    hooks: { save: true, open: true },
  });
  await editor.ready;

  // Stray post-ready error does not detach a running editor.
  receive({ event: "error", error: "ignored late error" });
  expect(listeners.size).toBe(1);

  expect(await editor.documents()).toEqual([
    { id: "tab-1", title: "aspirin", active: true, dirty: true, revision: "rev-3" },
  ]);
  await editor.load("CCO", "smiles", { name: "ethanol.smi" });
  await editor.load("CC", "smiles", { document: "tab-1", name: "ethane.smi" });
  await editor.markSaved();
  await editor.markSaved({ document: "tab-1", revision: "rev-3" });
  await expect(editor.load("C", "smiles", { name: 7 as unknown as string })).rejects.toThrow(
    TypeError,
  );
  await expect(editor.markSaved(null as unknown as Record<string, never>)).rejects.toThrow(
    TypeError,
  );
  await expect(editor.markSaved({ revision: 7 as unknown as string })).rejects.toThrow(TypeError);

  expect(calls.map(({ method, args }) => [method, args])).toEqual([
    ["documents", []],
    ["load", ["CCO", "smiles", { name: "ethanol.smi" }]],
    ["load", ["CC", "smiles", { document: "tab-1", name: "ethane.smi" }]],
    ["markSaved", []],
    ["markSaved", [{ document: "tab-1", revision: "rev-3" }]],
  ]);

  // onChange detail forwarding (valid detail vs legacy omitted detail).
  const revisions: (string | undefined)[] = [];
  const unsubscribe = editor.onChange((detail) => revisions.push(detail?.revision));
  receive({
    event: "change",
    dirty: true,
    detail: { source: "host", revision: "rev-4", document: "tab-1" },
  });
  receive({
    event: "change",
    dirty: true,
    detail: { source: "user", revision: "rev-5", document: "tab-1" },
  });
  receive({ event: "change", dirty: true });
  unsubscribe();
  expect(revisions).toEqual(["rev-4", "rev-5", undefined]);
  expect(changes).toEqual([
    { source: "host", revision: "rev-4", document: "tab-1" },
    { source: "user", revision: "rev-5", document: "tab-1" },
    undefined,
  ]);

  // Host save hook: origin/source filtering, success, cancellation, rejection, invalid payload.
  calls.length = 0;
  const saveDetails = { saveAs: false, name: "aspirin.rsk", document: "tab-1", revision: "rev-5" };
  listeners.forEach((listener) =>
    listener({
      source: {},
      origin: "https://frames.test",
      data: {
        hook: "save",
        hookId: 10,
        format: "rsk",
        bytes: new Uint8Array([1]),
        details: saveDetails,
      },
    }),
  );
  listeners.forEach((listener) =>
    listener({
      source: frame.contentWindow,
      origin: "https://evil.test",
      data: {
        hook: "save",
        hookId: 11,
        format: "rsk",
        bytes: new Uint8Array([1]),
        details: saveDetails,
      },
    }),
  );
  receive({
    hook: "save",
    hookId: 1,
    format: "rsk",
    bytes: new Uint8Array([1, 2]),
    details: saveDetails,
  });
  await new Promise((resolve) => setTimeout(resolve, 0));
  saveResult = "false";
  receive({
    hook: "save",
    hookId: 2,
    format: "rsk",
    bytes: new Uint8Array([3]),
    details: { ...saveDetails, saveAs: true },
  });
  await new Promise((resolve) => setTimeout(resolve, 0));
  saveResult = "throw";
  receive({
    hook: "save",
    hookId: 3,
    format: "rsk",
    bytes: new Uint8Array([4]),
    details: saveDetails,
  });
  await new Promise((resolve) => setTimeout(resolve, 0));
  saveResult = "undefined";
  receive({
    hook: "save",
    hookId: 30,
    format: "rsk",
    bytes: new Uint8Array([4]),
    details: saveDetails,
  });
  await new Promise((resolve) => setTimeout(resolve, 0));
  receive({ hook: "save", hookId: 4, format: "rsk", bytes: "not-bytes", details: saveDetails });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(calls).toEqual([
    { hookId: 1, result: true },
    { hookId: 2, result: false },
    { hookId: 3, error: "save rejected" },
    { hookId: 30, error: "onSave must return a boolean" },
    { hookId: 4, error: "Invalid save hook payload" },
  ]);

  // Host open hook: bytes, string, cancellation, invalid return, rejection.
  calls.length = 0;
  receive({ hook: "open", hookId: 5 });
  await new Promise((resolve) => setTimeout(resolve, 0));
  openResult = "string";
  receive({ hook: "open", hookId: 6 });
  await new Promise((resolve) => setTimeout(resolve, 0));
  openResult = "null";
  receive({ hook: "open", hookId: 7 });
  await new Promise((resolve) => setTimeout(resolve, 0));
  openResult = "invalid";
  receive({ hook: "open", hookId: 8 });
  await new Promise((resolve) => setTimeout(resolve, 0));
  openResult = "throw";
  receive({ hook: "open", hookId: 9 });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(calls).toEqual([
    { hookId: 5, result: { data: new Uint8Array([4, 5]), format: "rsk", name: "opened.rsk" } },
    {
      hookId: 6,
      result: { data: new TextEncoder().encode("CCO"), format: "auto", name: "ethanol.smi" },
    },
    { hookId: 7, result: null },
    { hookId: 8, error: "onOpen result data must be a string or Uint8Array" },
    { hookId: 9, error: "open rejected" },
  ]);

  editor.destroy();
  expect(listeners.size).toBe(0);
});

test("legacy frames reject unsupported name, markSaved, onSave and onOpen options and detach", async () => {
  // Intermediate frame advertising documents: true still lacks name/markSaved/hooks.
  const editor = embed(host);
  receive({ event: "ready", dirty: false, documents: true });
  await editor.ready;
  await expect(editor.markSaved()).rejects.toThrow("The editor frame does not support markSaved");
  await expect(editor.load("CCO", "smiles", { name: "ethanol.smi" })).rejects.toThrow(
    "The editor frame does not support document names",
  );
  editor.destroy();

  // Startup options (name, onSave, onOpen) on a legacy frame reject ready and detach.
  for (const opts of [{ name: "aspirin.rsk" }, { onSave: () => true }, { onOpen: () => null }]) {
    const dirtySeen: boolean[] = [];
    const legacy = embed(host, { ...opts, onDirtyChange: (value) => dirtySeen.push(value) });
    const legacyFrame = frame;
    receive({ event: "ready", dirty: true, documents: true });
    await expect(legacy.ready).rejects.toThrow("The editor frame does not support");
    expect(listeners.size).toBe(0);
    expect(legacyFrame.removed).toBe(1);
    expect(legacy.isDirty()).toBe(false);
    expect(dirtySeen).toEqual([]);
    receive({ event: "dirty", dirty: true });
    expect(legacy.isDirty()).toBe(false);
    expect(dirtySeen).toEqual([]);
    legacy.destroy();
  }
});

test("destroy while a host hook is pending suppresses late replies", async () => {
  let resolveSave!: (value: boolean) => void;
  let resolveOpen!: (value: { data: string }) => void;
  const posted: unknown[] = [];
  const editor = embed(host, {
    onSave: () => new Promise<boolean>((resolve) => (resolveSave = resolve)),
    onOpen: () => new Promise<{ data: string }>((resolve) => (resolveOpen = resolve)),
  });
  frame.contentWindow.postMessage = (message: unknown) => posted.push(message);
  receive({
    event: "ready",
    dirty: false,
    documents: true,
    markSaved: true,
    name: true,
    hooks: { save: true, open: true },
  });
  await editor.ready;
  receive({
    hook: "save",
    hookId: 1,
    format: "rsk",
    bytes: new Uint8Array([1]),
    details: { saveAs: false, name: "a.rsk", document: "tab-1", revision: "1" },
  });
  receive({ hook: "open", hookId: 2 });
  editor.destroy();
  resolveSave(true);
  resolveOpen({ data: "CCO" });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(posted).toEqual([]);
  expect(listeners.size).toBe(0);
});

test("embed() validates onCrash and handles startup crash distinctly from font and startup errors", async () => {
  expect(() => embed(host, { onCrash: "bad" as unknown as () => void })).toThrow(TypeError);

  const crashes: Error[] = [];
  const fontErrors: string[] = [];
  let unsubscribedCalled = false;
  const editor = embed(host, {
    timeout: 50,
    onError: (error) => fontErrors.push(error.message),
    onCrash: (error) => crashes.push(error),
  });
  const crashedFrame = frame;
  const stop = editor.onCrash(() => (unsubscribedCalled = true));
  stop();
  const lateSubCrashes: Error[] = [];
  editor.onCrash((error) => lateSubCrashes.push(error));

  // Recoverable font error does not trigger onCrash or detach.
  receive({ event: "fonterror", error: "missing font" });
  expect(fontErrors).toEqual(["missing font"]);
  expect(crashes).toEqual([]);
  expect(listeners.size).toBe(1);

  const waiting = editor.save("rsk");
  receive({ event: "crash", error: "panic during init" });
  await expect(editor.ready).rejects.toThrow("panic during init");
  await expect(waiting).rejects.toThrow("panic during init");
  await expect(editor.load("CCO", "smiles")).rejects.toThrow("panic during init");
  expect(crashes).toHaveLength(1);
  expect(crashes[0].name).toBe("ReshikiCrashError");
  expect(lateSubCrashes).toHaveLength(1);
  expect(unsubscribedCalled).toBe(false);
  expect(crashedFrame.removed).toBe(1);
  expect(listeners.size).toBe(0);
  expect(editor.isDirty()).toBe(false);

  // Duplicate crash or late ready does not notify again or flip dirty.
  receive({ event: "crash", error: "duplicate" });
  receive({ event: "ready", dirty: true });
  expect(crashes).toHaveLength(1);
  expect(editor.isDirty()).toBe(false);
  editor.destroy();
  expect(crashedFrame.removed).toBe(1);

  // Non-crash startup error does not fire onCrash.
  const startupCrashes: Error[] = [];
  const startupFailed = embed(host, { onCrash: (error) => startupCrashes.push(error) });
  receive({ event: "error", error: "WebGPU unavailable" });
  await expect(startupFailed.ready).rejects.toThrow("WebGPU unavailable");
  expect(startupCrashes).toEqual([]);
  startupFailed.destroy();
});

test("post-ready crash rejects pending/future calls, notifies once, preserves dirty until destroy, and rejects wrong source/origin", async () => {
  const originalError = console.error;
  const logged: unknown[] = [];
  console.error = (...args: unknown[]) => logged.push(args);
  try {
    const crashes: string[] = [];
    const dirtyEvents: boolean[] = [];
    const posted: unknown[] = [];
    let resolveSave!: (value: boolean) => void;
    const editor = embed(host, {
      onCrash: (error) => {
        crashes.push(`opt:${error.message}:dirty=${editor.isDirty()}`);
        throw new Error("host handler error");
      },
      onDirtyChange: (value) => dirtyEvents.push(value),
      onSave: () => new Promise<boolean>((resolve) => (resolveSave = resolve)),
    });
    editor.onCrash((error) => crashes.push(`sub:${error.name}:dirty=${editor.isDirty()}`));
    const crashedFrame = frame;
    frame.contentWindow.postMessage = (message: unknown) => posted.push(message);

    receive({
      event: "ready",
      dirty: true,
      documents: true,
      markSaved: true,
      name: true,
      hooks: { save: true, open: false },
    });
    await editor.ready;
    expect(editor.isDirty()).toBe(true);
    expect(dirtyEvents).toEqual([true]);

    // Forged crash messages from wrong source or origin are refused.
    listeners.forEach((listener) =>
      listener({
        source: {},
        origin: frameOrigin(),
        data: { event: "crash", error: "forged source" },
      }),
    );
    listeners.forEach((listener) =>
      listener({
        source: frame.contentWindow,
        origin: "https://evil.test",
        data: { event: "crash", error: "forged origin" },
      }),
    );
    expect(crashes).toEqual([]);
    expect(listeners.size).toBe(1);

    // Start an in-flight RPC call and an in-flight host save hook.
    const pendingSave = editor.save("rsk");
    receive({
      hook: "save",
      hookId: 1,
      format: "rsk",
      bytes: new Uint8Array([1]),
      details: { saveAs: false, name: "a.rsk", document: "tab-1", revision: "1" },
    });
    posted.length = 0;

    // Genuine post-ready crash.
    receive({ event: "crash", error: "renderer trap" });
    await expect(pendingSave).rejects.toThrow("renderer trap");
    await expect(editor.documents()).rejects.toThrow("renderer trap");
    await expect(editor.markSaved()).rejects.toThrow("renderer trap");
    expect(crashes).toEqual(["opt:renderer trap:dirty=true", "sub:ReshikiCrashError:dirty=true"]);
    expect(logged).toHaveLength(1);
    expect(dirtyEvents).toEqual([true]);
    expect(editor.isDirty()).toBe(true);
    expect(crashedFrame.removed).toBe(1);
    expect(listeners.size).toBe(0);

    // Late onCrash subscriber before destroy gets notified asynchronously once.
    const lateNotified: Error[] = [];
    editor.onCrash((error) => lateNotified.push(error))();
    editor.onCrash((error) => lateNotified.push(error));
    await Promise.resolve();
    expect(lateNotified).toHaveLength(1);
    expect(lateNotified[0].message).toBe("renderer trap");

    // Pending save hook resolving after crash does not post back to dead frame.
    resolveSave(true);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(posted).toEqual([]);

    // Explicit destroy clears the preserved dirty flag and stops further crash notices.
    expect(unload.size).toBe(1);
    const closing = new Event("beforeunload", { cancelable: true });
    unload.forEach((listener) => listener(closing));
    expect(closing.defaultPrevented).toBeTrue();
    editor.onCrash((error) => lateNotified.push(error));
    editor.destroy();
    await Promise.resolve();
    expect(lateNotified).toHaveLength(1);
    expect(unload.size).toBe(0);
    expect(editor.isDirty()).toBe(false);
    expect(crashedFrame.removed).toBe(1);
    await expect(editor.save("rsk")).rejects.toThrow("The editor was removed");

    // Calling destroy() inside the first onCrash listener stops later crash listeners.
    const afterDestroy: string[] = [];
    const doomed = embed(host, {
      onCrash: () => {
        afterDestroy.push(`first:dirty=${doomed.isDirty()}`);
        doomed.destroy();
      },
    });
    doomed.onCrash(() => afterDestroy.push("second"));
    receive({ event: "ready", dirty: true });
    receive({ event: "crash", error: "boom" });
    expect(afterDestroy).toEqual(["first:dirty=true"]);
    expect(doomed.isDirty()).toBe(false);
  } finally {
    console.error = originalError;
  }
});

test("embed() supports replacing the iframe after crash and keeps legacy frames working", async () => {
  const attached: unknown[] = [];
  const container = {
    append(node: unknown) {
      attached.push(node);
    },
  } as unknown as HTMLElement;

  const crashed: Error[] = [];
  const first = embed(container, { onCrash: (error) => crashed.push(error) });
  const firstFrame = frame;
  receive({ event: "ready", dirty: true, documents: true });
  await first.ready;
  expect(attached).toEqual([firstFrame]);

  receive({ event: "crash", error: "wasm trap" });
  expect(crashed).toHaveLength(1);
  expect(firstFrame.removed).toBe(1);
  expect(first.isDirty()).toBe(true);
  first.destroy();
  expect(first.isDirty()).toBe(false);

  // Replacement iframe in the same container works cleanly, including against a legacy frame.
  const secondCrashes: Error[] = [];
  const second = embed(container, { onCrash: (error) => secondCrashes.push(error) });
  const secondFrame = frame;
  expect(secondFrame).not.toBe(firstFrame);
  secondFrame.contentWindow.postMessage = (message: unknown) => {
    const msg = message as FrameCall;
    if (msg.method === "save") receive({ id: msg.id, result: "legacy-ok" });
  };
  receive({ event: "ready" });
  await second.ready;
  expect(await second.save("rsk")).toBe("legacy-ok");
  await expect(second.documents()).rejects.toThrow(
    "The editor frame does not support the document API",
  );
  expect(secondCrashes).toEqual([]);
  second.destroy();
  expect(secondFrame.removed).toBe(1);
  expect(listeners.size).toBe(0);
});

test("default embed() uses bundler-friendly srcdoc with 4 literal asset URLs, no inline code/styles, and safe escaping", async () => {
  const source = await readFile(new URL("../src/embed.js", import.meta.url), "utf8");
  for (const rel of [
    "../dist/frame.js",
    "../dist/frame-worker.js",
    "../dist/editor/reshiki_bg.wasm",
    "../dist/worker/reshiki_web_worker_bg.wasm",
  ]) {
    expect(source).toContain(`new URL("${rel}", import.meta.url)`);
  }
  expect(source).not.toContain("./frame.html");

  const hostileName = '"><script>alert(1)</script>&a=b';
  const editor = embed(host, {
    title: '</title><script>alert("xss")</script>',
    name: hostileName,
    fonts: ['fonts/a&"b.ttf'],
    cjkFont: "/cjk.otf",
    onSave: () => true,
    onOpen: () => null,
  });
  try {
    expect(frame.src).toBe("");
    expect(frame.title).toBe('</title><script>alert("xss")</script>');
    expect(frame.srcdoc).toContain('<div id="editor"></div>');
    expect(frame.srcdoc).not.toMatch(/<style\b/i);
    expect(frame.srcdoc).not.toMatch(/\bstyle=/i);
    // Only the single external module script tag exists, with empty body.
    expect(frame.srcdoc.match(/<script\b/gi)).toHaveLength(1);
    expect(frame.srcdoc).not.toContain("alert(1)");
    expect(frame.srcdoc).not.toContain('alert("xss")');

    const attrs = runtimeAttrs(frame.srcdoc);
    expect(attrs.type).toBe("module");
    expect(attrs.id).toBe("reshiki-runtime");
    expect(attrs["data-parent"]).toBe("https://example.test");
    for (const [attr, suffix] of [
      ["src", "/dist/frame.js"],
      ["data-editor-wasm", "/dist/editor/reshiki_bg.wasm"],
      ["data-worker", "/dist/frame-worker.js"],
      ["data-worker-wasm", "/dist/worker/reshiki_web_worker_bg.wasm"],
    ]) {
      const parsed = new URL(attrs[attr]);
      expect(parsed.pathname).toEndWith(suffix);
    }

    const params = new URLSearchParams(attrs["data-options"]);
    expect(params.get("name")).toBe(hostileName);
    expect(params.get("hooks")).toBe("save,open");
    expect(JSON.parse(params.get("fonts") ?? "null")).toEqual({
      fonts: ["https://example.test/app/fonts/a&%22b.ttf"],
      cjkFont: "https://example.test/cjk.otf",
    });
  } finally {
    editor.destroy();
  }
});

test("embed() uses inherited host origin on about:srcdoc/about:blank and rejects truly opaque or sandboxed hosts up front", async () => {
  const scope = globalThis as Record<string, unknown>;
  const doc = scope.document as { createElement: () => ReturnType<typeof makeFrame> };
  const savedLocation = scope.location;
  const savedOrigin = scope.origin;
  const savedCreateElement = doc.createElement;
  let created = 0;
  doc.createElement = () => {
    created += 1;
    return savedCreateElement();
  };
  const appended: unknown[] = [];
  const trackingHost = {
    append(node: unknown) {
      appended.push(node);
    },
  } as unknown as HTMLElement;
  try {
    // 1. Valid inherited origin on about:srcdoc and about:blank hosts (default and explicit frameUrl).
    for (const href of ["about:srcdoc", "about:blank"]) {
      created = 0;
      appended.length = 0;
      scope.location = { href, origin: "null" };
      scope.origin = "https://example.test";
      const editor = embed(trackingHost, { fonts: ["/fonts/a.ttf"], cjkFont: "/cjk.otf" });
      try {
        expect(created).toBe(1);
        expect(appended).toHaveLength(1);
        expect(frame.src).toBe("");
        const attrs = runtimeAttrs(frame.srcdoc);
        expect(attrs["data-parent"]).toBe("https://example.test");
        expect(
          JSON.parse(new URLSearchParams(attrs["data-options"]).get("fonts") ?? "null"),
        ).toEqual({
          fonts: ["https://example.test/fonts/a.ttf"],
          cjkFont: "https://example.test/cjk.otf",
        });

        // Messages with "null" origin, wrong origin, or wrong source are ignored;
        // messages from the inherited origin succeed.
        frame.contentWindow.postMessage = (message: unknown, origin: string) => {
          expect(origin).toBe("https://example.test");
          const msg = message as FrameCall;
          listeners.forEach((listener) =>
            listener({
              source: frame.contentWindow,
              origin: "https://example.test",
              data: { id: msg.id, result: "ok" },
            }),
          );
        };
        for (const bad of [
          { source: frame.contentWindow, origin: "null" },
          { source: frame.contentWindow, origin: "https://evil.test" },
          { source: {}, origin: "https://example.test" },
        ]) {
          listeners.forEach((listener) =>
            listener({ ...bad, data: { event: "ready", dirty: true } }),
          );
        }
        expect(editor.isDirty()).toBe(false);

        listeners.forEach((listener) =>
          listener({
            source: frame.contentWindow,
            origin: "https://example.test",
            data: { event: "ready", dirty: false, documents: true },
          }),
        );
        await editor.ready;
        expect(await editor.save("rsk")).toBe("ok");
      } finally {
        editor.destroy();
      }
      expect(listeners.size).toBe(0);

      // Explicit cross-origin frameUrl also works when the host inherits a valid origin.
      created = 0;
      appended.length = 0;
      const inheritedExplicit = embed(trackingHost, {
        frameUrl: "https://frames.test/frame.html",
      });
      try {
        expect(created).toBe(1);
        expect(appended).toHaveLength(1);
        expect(frame.src).toBe("https://frames.test/frame.html");
        expect(frame.srcdoc).toBe("");
        for (const bad of [
          { source: frame.contentWindow, origin: "null" },
          { source: frame.contentWindow, origin: "https://example.test" },
          { source: {}, origin: "https://frames.test" },
        ]) {
          listeners.forEach((listener) =>
            listener({ ...bad, data: { event: "ready", dirty: true } }),
          );
        }
        expect(inheritedExplicit.isDirty()).toBe(false);
        listeners.forEach((listener) =>
          listener({
            source: frame.contentWindow,
            origin: "https://frames.test",
            data: { event: "ready", dirty: false },
          }),
        );
        await inheritedExplicit.ready;
      } finally {
        inheritedExplicit.destroy();
      }
      expect(listeners.size).toBe(0);
    }

    // 2. Truly opaque hosts — including sandboxed HTTPS pages where location.href/origin
    // look HTTPS but globalThis.origin is "null" — reject up front for both default and
    // explicit frameUrl without creating a frame or attaching a message listener.
    for (const [href, locOrigin, winOrigin] of [
      ["about:srcdoc", "null", "null"],
      ["about:blank", "null", undefined],
      ["data:text/html,hello", "null", "null"],
      ["file:///tmp/index.html", "null", "null"],
      ["https://example.test/sandboxed.html", "https://example.test", "null"],
    ] as const) {
      for (const opts of [
        { fonts: ["/fonts/a.ttf"] },
        { frameUrl: "https://frames.test/frame.html" },
      ]) {
        created = 0;
        appended.length = 0;
        scope.location = { href, origin: locOrigin };
        scope.origin = winOrigin;
        const opaque = embed(trackingHost, opts);
        await expect(opaque.ready).rejects.toThrow("non-opaque page origin");
        await expect(opaque.save("rsk")).rejects.toThrow("non-opaque page origin");
        expect(created).toBe(0);
        expect(appended).toEqual([]);
        expect(listeners.size).toBe(0);
        expect(opaque.isDirty()).toBe(false);
        opaque.destroy();
      }
    }

    // 3. Ordinary HTTPS host works with a valid explicit cross-origin frameUrl and rejects
    // an opaque frameUrl without creating a frame or attaching a listener.
    created = 0;
    appended.length = 0;
    scope.location = { href: "https://example.test/app/", origin: "https://example.test" };
    scope.origin = "https://example.test";
    const explicit = embed(trackingHost, { frameUrl: "https://frames.test/frame.html" });
    try {
      expect(created).toBe(1);
      expect(appended).toHaveLength(1);
      expect(frame.src).toBe("https://frames.test/frame.html");
      expect(frame.srcdoc).toBe("");
      for (const bad of [
        { source: frame.contentWindow, origin: "null" },
        { source: frame.contentWindow, origin: "https://example.test" },
        { source: {}, origin: "https://frames.test" },
      ]) {
        listeners.forEach((listener) =>
          listener({ ...bad, data: { event: "ready", dirty: true } }),
        );
      }
      expect(explicit.isDirty()).toBe(false);
      listeners.forEach((listener) =>
        listener({
          source: frame.contentWindow,
          origin: "https://frames.test",
          data: { event: "ready", dirty: false },
        }),
      );
      await explicit.ready;
    } finally {
      explicit.destroy();
    }
    expect(listeners.size).toBe(0);

    created = 0;
    appended.length = 0;
    const opaqueUrl = embed(trackingHost, { frameUrl: "about:blank" });
    await expect(opaqueUrl.ready).rejects.toThrow("non-opaque origin");
    expect(created).toBe(0);
    expect(appended).toEqual([]);
    expect(listeners.size).toBe(0);
    opaqueUrl.destroy();
  } finally {
    doc.createElement = savedCreateElement;
    scope.location = savedLocation;
    if (savedOrigin === undefined) delete scope.origin;
    else scope.origin = savedOrigin;
  }
});

test("embed() supports readOnly, theme, protectUnsaved, undo, redo and focus with strict legacy-frame checks", async () => {
  expect(() => embed(host, { readOnly: "yes" as unknown as boolean })).toThrow(TypeError);
  expect(() => embed(host, { theme: "sepia" as unknown as "dark" })).toThrow(TypeError);

  // Explicit readOnly: false strips stray readOnly query param from frameUrl.
  const stripped = embed(host, {
    frameUrl: "https://frames.test/frame.html?readOnly=true",
    readOnly: false,
  });
  expect(new URL(frame.src).searchParams.get("readOnly")).toBeNull();
  stripped.destroy();

  // Default srcdoc carries readOnly and theme in data-options.
  const srcdocEditor = embed(host, { readOnly: true, theme: "dark" });
  const srcdocParams = new URLSearchParams(runtimeAttrs(frame.srcdoc)["data-options"]);
  expect(srcdocParams.get("readOnly")).toBe("true");
  expect(srcdocParams.get("theme")).toBe("dark");
  srcdocEditor.destroy();

  // Capable frame: readOnly, theme, protectUnsaved, undo, redo, focus all work.
  const calls: FrameCall[] = [];
  const editor = embed(host, {
    frameUrl: "https://frames.test/frame.html",
    readOnly: true,
    theme: "light",
  });
  const url = new URL(frame.src);
  expect(url.searchParams.get("readOnly")).toBe("true");
  expect(url.searchParams.get("theme")).toBe("light");
  frame.contentWindow.postMessage = (message: unknown, origin: string) => {
    expect(origin).toBe("https://frames.test");
    const msg = message as FrameCall;
    calls.push(msg);
    if (msg.method === "load") receive({ id: msg.id, result: { warnings: [] } });
    else receive({ id: msg.id, result: undefined });
  };
  receive({
    event: "ready",
    dirty: false,
    documents: true,
    markSaved: true,
    name: true,
    protectUnsaved: true,
    undo: true,
    redo: true,
    focus: true,
    readOnly: true,
    theme: true,
    hooks: { save: false, open: false },
  });
  await editor.ready;

  await editor.load("CCO", "smiles", { protectUnsaved: true });
  await editor.load("CC", "smiles", { document: "tab-1", protectUnsaved: true });
  await editor.load("C", "smiles", { protectUnsaved: false });
  await editor.undo();
  await editor.redo();
  await editor.focus();
  await editor.focus({ preventScroll: true });
  expect(frame.focused).toEqual([[], [{ preventScroll: true }]]);
  expect(calls.map(({ method, args }) => [method, args])).toEqual([
    ["load", ["CCO", "smiles", { protectUnsaved: true }]],
    ["load", ["CC", "smiles", { document: "tab-1", protectUnsaved: true }]],
    ["load", ["C", "smiles"]],
    ["undo", []],
    ["redo", []],
    ["focus", []],
    ["focus", [{ preventScroll: true }]],
  ]);
  await expect(
    editor.load("C", "smiles", { protectUnsaved: "true" as unknown as boolean }),
  ).rejects.toThrow(TypeError);
  await expect(editor.focus(null as unknown as FocusOptions)).rejects.toThrow(TypeError);
  await expect(editor.focus({ preventScroll: 1 as unknown as boolean })).rejects.toThrow(TypeError);
  editor.destroy();

  // Legacy frames: readOnly: true and theme reject startup and detach instead of giving false assurances.
  for (const opts of [{ readOnly: true }, { theme: "dark" as const }]) {
    const legacy = embed(host, opts);
    const legacyFrame = frame;
    receive({
      event: "ready",
      dirty: false,
      documents: true,
      markSaved: true,
      name: true,
      hooks: { save: false, open: false },
    });
    await expect(legacy.ready).rejects.toThrow("The editor frame does not support");
    expect(legacyFrame.removed).toBe(1);
    expect(listeners.size).toBe(0);
    legacy.destroy();
  }

  // Legacy frame without new capabilities rejects protectUnsaved: true, undo, redo, focus without posting,
  // while permitting readOnly: false and unprotected load.
  const legacyCalls: FrameCall[] = [];
  const legacy = embed(host, { readOnly: false });
  frame.contentWindow.postMessage = (message: unknown) => {
    const msg = message as FrameCall;
    legacyCalls.push(msg);
    if (msg.method === "load") receive({ id: msg.id, result: { warnings: [] } });
  };
  const queuedProtected = legacy.load("CCO", "smiles", { protectUnsaved: true });
  receive({ event: "ready", dirty: false, documents: true, markSaved: true, name: true });
  await legacy.ready;
  await expect(queuedProtected).rejects.toThrow("does not support protectUnsaved");
  await expect(legacy.load("CC", "smiles", { protectUnsaved: true })).rejects.toThrow(
    "does not support protectUnsaved",
  );
  await expect(legacy.undo()).rejects.toThrow("does not support undo");
  await expect(legacy.redo()).rejects.toThrow("does not support redo");
  await expect(legacy.focus()).rejects.toThrow("does not support focus");
  expect(frame.focused).toEqual([]);
  expect(legacyCalls).toEqual([]);
  await legacy.load("C", "smiles", { protectUnsaved: false });
  expect(legacyCalls.map(({ method, args }) => [method, args])).toEqual([
    ["load", ["C", "smiles"]],
  ]);
  legacy.destroy();
  expect(listeners.size).toBe(0);
});

test("embed() supports opt-in xtb panel RPC (cancellation, bounds, exact copy, error cleanup, origin checks, teardown) and host calculate()", async () => {
  for (const bad of [null, 123, {}, { runJob: "bad" }, { calculate: false }]) {
    expect(() => embed(host, { xtb: bad as never })).toThrow(TypeError);
  }
  expect(listeners.size).toBe(0);

  // Without xtb: no hooks=xtb, unsolicited xtb messages ignored, calculate() rejects.
  const postedNoXtb: unknown[] = [];
  const plain = embed(host);
  expect(new URLSearchParams(runtimeAttrs(frame.srcdoc)["data-options"]).get("hooks")).toBeNull();
  frame.contentWindow.postMessage = (message: unknown) => postedNoXtb.push(message);
  receive({ event: "ready", hooks: { save: false, open: false, xtb: false } });
  await plain.ready;
  receive({ hook: "xtb", hookId: 1, request: new Uint8Array([1]) });
  receive({ hook: "xtb-cancel", hookId: 1 });
  expect(postedNoXtb).toEqual([]);
  await expect(plain.calculate()).rejects.toThrow("No xTB provider");
  plain.destroy();

  // Legacy frame rejects runJob provider, while calculate-only provider still works without hooks=xtb.
  const legacyRunJob = embed(host, { xtb: { runJob: async () => new Uint8Array() } });
  const legacyFrame = frame;
  receive({ event: "ready", hooks: { save: false, open: false } });
  await expect(legacyRunJob.ready).rejects.toThrow("does not support xtb");
  expect(legacyFrame.removed).toBe(1);

  const calcOnly = embed(host, {
    xtb: {
      calculate: async ({ rsk }) => ({
        energy: rsk.length,
        positions: [[0, 0, 0]],
        numbers: [6],
        gradient: [[0, 0, 0]],
        converged: true,
        steps: 1,
      }),
    },
  });
  expect(new URLSearchParams(runtimeAttrs(frame.srcdoc)["data-options"]).get("hooks")).toBeNull();
  frame.contentWindow.postMessage = (message: unknown) => {
    const msg = message as FrameCall;
    if (msg.method === "save") receive({ id: msg.id, result: "rsk-data" });
  };
  receive({ event: "ready", hooks: { save: false, open: false } });
  await calcOnly.ready;
  expect((await calcOnly.calculate()).energy).toBe("rsk-data".length);
  await expect(calcOnly.calculate({ document: "tab-2" })).rejects.toThrow("document API");
  calcOnly.destroy();

  // Explicit frameUrl sets hooks=xtb.
  const urlOnly = embed(host, {
    frameUrl: "https://frames.test/frame.html",
    xtb: { runJob: async () => new Uint8Array() },
  });
  expect(new URL(frame.src).searchParams.get("hooks")).toBe("xtb");
  urlOnly.destroy();

  // Full provider in srcdoc: round-trip, origin filter, cancel, error cleanup, subarray/Buffer copy, bounds, calculate, teardown.
  const posted: { message: Record<string, unknown>; origin: string }[] = [];
  const signals = new Map<number, AbortSignal>();
  const resolvers = new Map<number, (bytes: Uint8Array) => void>();
  const calcSignals: AbortSignal[] = [];
  const calcSeen: unknown[][] = [];
  const backingBuffer = Buffer.from([9, 10, 20, 30, 40]);
  const editor = embed(host, {
    xtb: {
      runJob(request: Uint8Array, { signal }: { signal: AbortSignal }) {
        const tag = request[0];
        signals.set(tag, signal);
        if (tag === 1) return Promise.resolve(new Uint8Array([10, 20]));
        if (tag === 2) {
          const err = new Error("converged failed");
          err.name = "XtbError";
          return Promise.reject(err);
        }
        if (tag === 41) return Promise.resolve("wrong-type" as unknown as Uint8Array);
        if (tag === 42) return Promise.resolve(new Uint8Array(64 * 1024 * 1024 + 1));
        if (tag === 43) return Promise.resolve(new Uint8Array([9, 10, 20, 30, 40]).subarray(1, 3));
        if (tag === 44) return Promise.resolve(new Uint8Array(5 * 1024 * 1024));
        if (tag === 45) return Promise.resolve(new Uint8Array([7, 8]));
        if (tag === 47) return Promise.resolve(backingBuffer.subarray(1, 3));
        return new Promise<Uint8Array>((resolve) => resolvers.set(tag, resolve));
      },
      calculate(input: { rsk: string }, opts?: Record<string, unknown>) {
        const { signal, ...rest } = opts ?? {};
        expect(signal).toBeInstanceOf(AbortSignal);
        calcSignals.push(signal as AbortSignal);
        calcSeen.push([input, rest]);
        if (rest.maxSteps === 99) return new Promise<never>(() => {});
        return Promise.resolve({
          energy: -4.2,
          positions: [[0, 0, 0]],
          numbers: [8],
          gradient: [[0, 0, 0]],
          converged: true,
          steps: 1,
        });
      },
    },
  });
  expect(new URLSearchParams(runtimeAttrs(frame.srcdoc)["data-options"]).get("hooks")).toBe("xtb");
  const rpcCalls: FrameCall[] = [];
  frame.contentWindow.postMessage = (message: unknown, origin: string) => {
    const msg = message as Record<string, unknown>;
    posted.push({ message: msg, origin });
    if (msg.method === "save") {
      rpcCalls.push(msg as unknown as FrameCall);
      const target = (msg.args as unknown[])[1] as { document?: string } | undefined;
      receive({ id: msg.id, result: target?.document ? `rsk:${target.document}` : "rsk:front" });
    }
  };
  receive({
    event: "ready",
    dirty: false,
    documents: true,
    markSaved: true,
    name: true,
    hooks: { save: false, open: false, xtb: true },
  });
  await editor.ready;

  // Success & error round-trips, and wrong source/origin filtering.
  receive({ hook: "xtb", hookId: 1, request: new Uint8Array([1]) });
  receive({ hook: "xtb", hookId: 2, request: new Uint8Array([2]) });
  for (const listener of listeners) {
    listener({
      source: {},
      origin: frameOrigin(),
      data: { hook: "xtb", hookId: 50, request: new Uint8Array([1]) },
    });
    listener({
      source: frame.contentWindow,
      origin: "https://evil.test",
      data: { hook: "xtb", hookId: 51, request: new Uint8Array([1]) },
    });
  }
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(posted).toEqual([
    { message: { hookId: 1, result: new Uint8Array([10, 20]) }, origin: frameOrigin() },
    {
      message: { hookId: 2, error: "converged failed", errorName: "XtbError" },
      origin: frameOrigin(),
    },
  ]);

  // Cancellation aborts host signal and suppresses late replies; wrong-origin cancel is ignored.
  posted.length = 0;
  receive({ hook: "xtb", hookId: 3, request: new Uint8Array([3]) });
  for (const listener of listeners) {
    listener({
      source: frame.contentWindow,
      origin: "https://evil.test",
      data: { hook: "xtb-cancel", hookId: 3 },
    });
  }
  expect(signals.get(3)?.aborted).toBe(false);
  receive({ hook: "xtb-cancel", hookId: 3 });
  expect(signals.get(3)?.aborted).toBe(true);
  resolvers.get(3)?.(new Uint8Array([99]));
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(posted).toEqual([]);

  // Wrong reply type, >64 MiB reply, and DataCloneError all reply with error and free the hookId slot.
  receive({ hook: "xtb", hookId: 41, request: new Uint8Array([41]) });
  receive({ hook: "xtb", hookId: 42, request: new Uint8Array([42]) });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(posted).toEqual([
    {
      message: { hookId: 41, error: "xtb.runJob must return a Uint8Array", errorName: "TypeError" },
      origin: frameOrigin(),
    },
    {
      message: { hookId: 42, error: "xTB response exceeds 64 MiB", errorName: "RangeError" },
      origin: frameOrigin(),
    },
  ]);
  posted.length = 0;
  const origPost = frame.contentWindow.postMessage;
  let failOnce = true;
  frame.contentWindow.postMessage = (message: unknown, origin: string) => {
    const msg = message as Record<string, unknown>;
    if (failOnce && msg.hookId === 45 && "result" in msg) {
      failOnce = false;
      throw Object.assign(new Error("could not clone"), { name: "DataCloneError" });
    }
    origPost(message, origin);
  };
  receive({ hook: "xtb", hookId: 45, request: new Uint8Array([45]) });
  await new Promise((resolve) => setTimeout(resolve, 0));
  frame.contentWindow.postMessage = origPost;
  expect(posted).toEqual([
    {
      message: { hookId: 45, error: "could not clone", errorName: "DataCloneError" },
      origin: frameOrigin(),
    },
  ]);
  // Slot cleanup verified by reusing hookId 41.
  posted.length = 0;
  receive({ hook: "xtb", hookId: 41, request: new Uint8Array([1]) });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(posted[0]?.message).toEqual({ hookId: 41, result: new Uint8Array([10, 20]) });

  // Subarray views (both Uint8Array and Buffer subclass) copy into exact-length plain Uint8Array.
  posted.length = 0;
  receive({ hook: "xtb", hookId: 43, request: new Uint8Array([43]) });
  receive({ hook: "xtb", hookId: 47, request: new Uint8Array([47]) });
  await new Promise((resolve) => setTimeout(resolve, 0));
  backingBuffer[1] = 0xff;
  for (const entry of posted) {
    const res = entry.message.result as Uint8Array;
    expect(res.constructor).toBe(Uint8Array);
    expect(res.buffer.byteLength).toBe(2);
    expect(res).toEqual(new Uint8Array([10, 20]));
  }

  // 4 MiB request cap vs 64 MiB reply cap, invalid payload, duplicate hookId, and concurrency cap (8).
  posted.length = 0;
  receive({ hook: "xtb", hookId: 4, request: "not-bytes" });
  expect(posted.pop()?.message).toEqual({ hookId: 4, error: "Invalid xTB hook payload" });
  receive({ hook: "xtb", hookId: 46, request: new Uint8Array(4 * 1024 * 1024 + 1) });
  expect(posted.pop()?.message).toEqual({ hookId: 46, error: "xTB request exceeds 4 MiB" });
  receive({ hook: "xtb", hookId: 44, request: new Uint8Array([44]) });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect((posted.pop()?.message?.result as Uint8Array | undefined)?.byteLength).toBe(
    5 * 1024 * 1024,
  );
  for (let i = 10; i < 18; i += 1)
    receive({ hook: "xtb", hookId: i, request: new Uint8Array([i]) });
  receive({ hook: "xtb", hookId: 10, request: new Uint8Array([10]) });
  expect(posted.pop()?.message).toEqual({ hookId: 10, error: "Duplicate xTB hookId" });
  receive({ hook: "xtb", hookId: 18, request: new Uint8Array([18]) });
  expect(posted.pop()?.message).toEqual({ hookId: 18, error: "Too many concurrent xTB requests" });
  for (let i = 10; i < 18; i += 1) receive({ hook: "xtb-cancel", hookId: i });

  // Host calculate() snapshots via save("rsk") stripping `document`; destroy() aborts runJob & calculate().
  rpcCalls.length = 0;
  calcSeen.length = 0;
  expect(
    (
      await editor.calculate({
        document: "tab-2",
        method: "gxtb",
        optimize: true,
        frequencies: true,
        hessian: "analytic",
        maxSteps: 10,
      })
    ).energy,
  ).toBe(-4.2);
  expect(rpcCalls.map(({ method, args }) => [method, args])).toEqual([
    ["save", ["rsk", { document: "tab-2" }]],
  ]);
  expect(calcSeen).toEqual([
    [
      { rsk: "rsk:tab-2" },
      { method: "gxtb", optimize: true, frequencies: true, hessian: "analytic", maxSteps: 10 },
    ],
  ]);

  receive({ hook: "xtb", hookId: 30, request: new Uint8Array([30]) });
  const pendingCalc = editor.calculate({ optimize: true, maxSteps: 99 }).catch((e) => e);
  await new Promise((resolve) => setTimeout(resolve, 0));
  editor.destroy();
  expect(signals.get(30)?.aborted).toBe(true);
  expect(calcSignals.at(-1)?.aborted).toBe(true);
  expect((await pendingCalc).message).toContain("The editor was removed");

  // Frame crash also aborts pending programmatic calculate() without an external signal.
  let crashedCalcSignal: AbortSignal | undefined;
  const crashing = embed(host, {
    xtb: {
      runJob: async () => new Uint8Array(),
      calculate: (_input, opts) => {
        crashedCalcSignal = opts?.signal;
        return new Promise<never>(() => {});
      },
    },
  });
  frame.contentWindow.postMessage = (message: unknown) => {
    const msg = message as FrameCall;
    if (msg.method === "save") receive({ id: msg.id, result: "rsk:front" });
  };
  receive({ event: "ready", hooks: { save: false, open: false, xtb: true } });
  await crashing.ready;
  const crashedCalc = crashing.calculate().catch((e) => e);
  await new Promise((resolve) => setTimeout(resolve, 0));
  receive({ event: "crash", error: "frame panic" });
  expect(crashedCalcSignal?.aborted).toBe(true);
  expect((await crashedCalc).message).toContain("frame panic");
  crashing.destroy();
  expect(listeners.size).toBe(0);
});
