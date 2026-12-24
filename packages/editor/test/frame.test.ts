// The inline script of frame.html, run against a stub editor and just enough
// of a page: it must post only to the page that embeds it, fetch fonts only
// from that page's origin or its own, and forward editor state to its host.
import { expect, test } from "bun:test";
import { cp, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

interface Posted {
  message: {
    event?: string;
    dirty?: boolean;
    documents?: boolean;
    markSaved?: boolean;
    name?: boolean;
    protectUnsaved?: boolean;
    undo?: boolean;
    redo?: boolean;
    focus?: boolean;
    readOnly?: boolean;
    theme?: boolean;
    hooks?: { save: boolean; open: boolean; xtb?: boolean };
    detail?: { source: "user" | "host"; revision: string; document: string };
    title?: string;
    id?: number | string;
    hook?: string;
    hookId?: number;
    format?: string;
    bytes?: Uint8Array;
    request?: Uint8Array;
    details?: { saveAs: boolean; name: string; document: string; revision: string };
    result?: unknown;
    error?: string;
    errorName?: string;
  };
  origin: string;
}
interface MountedOptions {
  fonts?: string[];
  cjkFont?: unknown;
  name?: string;
  readOnly?: boolean;
  theme?: string;
  onChange?: (detail?: { source: "user" | "host"; revision: string; document: string }) => void;
  onDirtyChange?: (dirty: boolean) => void;
  onTitleChange?: (title: string) => void;
  onTabChange?: (id: string) => void;
  onSave?: (
    format: string,
    bytes: Uint8Array,
    details: { saveAs: boolean; name: string; document: string; revision: string },
  ) => Promise<boolean>;
  onOpen?: () => Promise<null | { data: Uint8Array; format: string; name?: string }>;
  xtb?: { runJob: (request: Uint8Array, options: { signal: AbortSignal }) => Promise<Uint8Array> };
  onError?: (error: Error) => void;
  onCrash?: (error: Error) => void;
}
type Listener = (event: { source: unknown; origin: string; data: unknown }) => unknown;

const html = await readFile(new URL("../src/frame.html", import.meta.url), "utf8");
const script = /<script type="module">([\s\S]*?)<\/script>/.exec(html)?.[1] ?? "";

const defaultEditorStub = (dirty = false) =>
  `export const mount = async (_element, options) => {
     globalThis.mounted = options;
     const editor = {
       isDirty: () => ${JSON.stringify(dirty)},
       documents: async () => [{ id: "tab-1", title: options.name ?? "Untitled", active: true, dirty: ${JSON.stringify(dirty)}, revision: "rev-1" }],
       markSaved: async (opts) => { globalThis.lastMarkSaved = opts; },
       load: async (data, format, opts) => ({ warnings: [format + ":" + data + (opts?.document ? ":" + opts.document : "") + (opts?.name ? "#" + opts.name : "") + (opts?.protectUnsaved ? "!protect" : "")] }),
       save: async (format, opts) => "saved " + format + (opts?.document ? ":" + opts.document : ""),
       exportImage: async (format, opts) => "image " + format + (opts?.document ? ":" + opts.document : ""),
       undo: async () => { (globalThis.actions ??= []).push("undo"); },
       redo: async () => { (globalThis.actions ??= []).push("redo"); },
       focus: async (opts) => { (globalThis.actions ??= []).push(["focus", opts ?? null]); },
     };
     Object.defineProperty(editor, Symbol.for("reshiki.capabilities"), {
       value: Object.freeze({
         readOnly: options.readOnly === true,
         theme: options.theme !== undefined,
         protectUnsaved: true,
         undo: true,
         redo: true,
         focus: true,
         xtb: typeof options.xtb?.runJob === "function",
       }),
     });
     return editor;
   };`;

/** Runs the frame script as a page at `frame`, embedded by a page on `embedder`. */
async function run(
  frame: string,
  embedder: string,
  options: { dirty?: boolean; editorModule?: string } = {},
) {
  const folder = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
  await writeFile(
    join(folder, "editor.js"),
    options.editorModule ?? defaultEditorStub(options.dirty),
  );
  await writeFile(join(folder, "frame.js"), script);
  const posted: Posted[] = [];
  const listeners: Listener[] = [];
  const parent = {
    postMessage: (message: Posted["message"], origin: string) => posted.push({ message, origin }),
  };
  Object.assign(globalThis, {
    parent,
    location: new URL(frame),
    document: { referrer: `${embedder}/page.html`, getElementById: () => ({}) },
    addEventListener: (_: string, listener: Listener) => listeners.push(listener),
  });
  await import(pathToFileURL(join(folder, "frame.js")).href);
  await new Promise((resolve) => setTimeout(resolve, 0));
  const mounted = (globalThis as { mounted?: MountedOptions }).mounted;
  return { posted, listeners, parent, mounted };
}

test("the frame posts only to the page that embeds it", async () => {
  const { posted, listeners, parent } = await run(
    "https://frames.test/frame.html",
    "https://app.test",
  );
  expect(posted).toEqual([
    {
      message: {
        event: "ready",
        dirty: false,
        documents: true,
        markSaved: true,
        name: true,
        protectUnsaved: true,
        undo: true,
        redo: true,
        focus: true,
        readOnly: false,
        theme: false,
        hooks: { save: false, open: false, xtb: false },
      },
      origin: "https://app.test",
    },
  ]);
  const call = { id: 1, method: "save", args: ["rsk"] };
  // Another page or another window that got hold of the frame is not answered.
  await listeners[0]({ source: parent, origin: "https://other.test", data: call });
  await listeners[0]({ source: {}, origin: "https://app.test", data: call });
  // Only load, save, exportImage and documents are in the method allowlist.
  for (const method of ["isDirty", "onDirtyChange", "onTitleChange", "onTabChange", "destroy"]) {
    await listeners[0]({ source: parent, origin: "https://app.test", data: { id: 99, method } });
  }
  await listeners[0]({
    source: parent,
    origin: "https://other.test",
    data: { id: 100, method: "documents" },
  });
  expect(posted).toHaveLength(1);
  await listeners[0]({ source: parent, origin: "https://app.test", data: call });
  expect(posted[1]).toEqual({
    message: { id: 1, result: "saved rsk" },
    origin: "https://app.test",
  });
  await listeners[0]({
    source: parent,
    origin: "https://app.test",
    data: { id: 2, method: "documents", args: [] },
  });
  expect(posted[2]).toEqual({
    message: {
      id: 2,
      result: [{ id: "tab-1", title: "Untitled", active: true, dirty: false, revision: "rev-1" }],
    },
    origin: "https://app.test",
  });
});

test("the frame posts the initial dirty snapshot on ready and forwards dirty, title, tab and change events", async () => {
  const { posted, mounted } = await run("https://frames.test/frame.html", "https://app.test", {
    dirty: true,
  });
  expect(posted).toEqual([
    {
      message: {
        event: "ready",
        dirty: true,
        documents: true,
        markSaved: true,
        name: true,
        protectUnsaved: true,
        undo: true,
        redo: true,
        focus: true,
        readOnly: false,
        theme: false,
        hooks: { save: false, open: false, xtb: false },
      },
      origin: "https://app.test",
    },
  ]);

  mounted?.onDirtyChange?.(false);
  mounted?.onDirtyChange?.(true);
  mounted?.onTitleChange?.("Untitled • — ReShiki");
  mounted?.onChange?.({ source: "user", revision: "rev-2", document: "tab-1" });
  mounted?.onTabChange?.("tab-2");
  mounted?.onTitleChange?.("Untitled — ReShiki");

  expect(posted.slice(1)).toEqual([
    { message: { event: "dirty", dirty: false }, origin: "https://app.test" },
    { message: { event: "dirty", dirty: true }, origin: "https://app.test" },
    { message: { event: "title", title: "Untitled • — ReShiki" }, origin: "https://app.test" },
    {
      message: {
        event: "change",
        detail: { source: "user", revision: "rev-2", document: "tab-1" },
        dirty: true,
      },
      origin: "https://app.test",
    },
    { message: { event: "tab", id: "tab-2", dirty: true }, origin: "https://app.test" },
    { message: { event: "title", title: "Untitled — ReShiki" }, origin: "https://app.test" },
  ]);
});

// Callbacks fired while mount() is still running (such as font errors or early
// state notifications) are posted as they occur, before { event: "ready", dirty }.
test("pre-ready callbacks are posted in order before ready", async () => {
  const { posted } = await run("https://frames.test/frame.html", "https://app.test", {
    editorModule: `export const mount = async (_element, options) => {
      globalThis.mounted = options;
      options.onError?.(new Error("early font warning"));
      options.onTitleChange?.("Untitled — ReShiki");
      options.onChange?.();
      options.onDirtyChange?.(true);
      options.onTabChange?.("tab-1");
      return { isDirty: () => true };
    };`,
  });
  expect(posted).toEqual([
    {
      message: { event: "fonterror", error: "early font warning" },
      origin: "https://app.test",
    },
    { message: { event: "title", title: "Untitled — ReShiki" }, origin: "https://app.test" },
    { message: { event: "change" }, origin: "https://app.test" },
    { message: { event: "dirty", dirty: true }, origin: "https://app.test" },
    { message: { event: "tab", id: "tab-1" }, origin: "https://app.test" },
    {
      message: {
        event: "ready",
        dirty: true,
        documents: false,
        markSaved: false,
        name: true,
        protectUnsaved: false,
        undo: false,
        redo: false,
        focus: false,
        readOnly: false,
        theme: false,
        hooks: { save: false, open: false, xtb: false },
      },
      origin: "https://app.test",
    },
  ]);
});

test("rejected mount posts an error event and rejects incoming method calls", async () => {
  const { posted, listeners, parent } = await run(
    "https://frames.test/frame.html",
    "https://app.test",
    {
      editorModule: `export const mount = async () => {
        throw new Error("mount failed");
      };`,
    },
  );
  expect(posted).toEqual([
    { message: { event: "error", error: "Error: mount failed" }, origin: "https://app.test" },
  ]);
  await listeners[0]({
    source: parent,
    origin: "https://app.test",
    data: { id: 2, method: "save", args: ["rsk"] },
  });
  expect(posted[1]).toEqual({
    message: { id: 2, error: "mount failed" },
    origin: "https://app.test",
  });
});

test("the frame loads fonts only from its own origin or the embedding page's", async () => {
  const fonts = {
    fonts: [
      "https://app.test/fonts/a.ttf",
      "https://frames.test/b.ttf",
      "https://elsewhere.test/c.ttf",
    ],
    cjkFont: "https://elsewhere.test/cjk.otf",
  };
  const { posted, mounted } = await run(
    `https://frames.test/frame.html?fonts=${encodeURIComponent(JSON.stringify(fonts))}`,
    "https://app.test",
  );
  expect(mounted?.fonts).toEqual(["https://app.test/fonts/a.ttf", "https://frames.test/b.ttf"]);
  expect(mounted?.cjkFont).toBe(false);
  expect(posted.filter(({ message }) => message.event === "fonterror")).toEqual(
    ["https://elsewhere.test/c.ttf", "https://elsewhere.test/cjk.otf"].map((font) => ({
      message: {
        event: "fonterror",
        error: `The font ${font} is not on this page's origin, so it was not loaded`,
      },
      origin: "https://app.test",
    })),
  );
});

// The frame script with the real font loader and the real fetch, against two
// local servers: `site` is the frame's and the embedding page's origin, and
// `elsewhere` is a third one that `site` redirects a font to.
test("the frame does not follow a font that redirects to another origin", async () => {
  const followed: string[] = [];
  const elsewhere = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    fetch(request) {
      followed.push(new URL(request.url).pathname);
      return new Response("elsewhere");
    },
  });
  const site = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    fetch(request) {
      const { pathname } = new URL(request.url);
      return pathname.startsWith("/moved")
        ? Response.redirect(`http://127.0.0.1:${elsewhere.port}${pathname}`, 302)
        : new Response("font");
    },
  });
  try {
    const origin = `http://127.0.0.1:${site.port}`;
    const fonts = {
      fonts: [`${origin}/a.ttf`, `${origin}/moved.ttf`],
      cjkFont: `${origin}/moved-cjk.otf`,
    };
    const folder = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
    const loader = new URL("../src/fonts.js", import.meta.url).href;
    // As mount in editor.js: the options go to loadFonts as they are.
    await writeFile(
      join(folder, "editor.js"),
      `import { loadFonts } from ${JSON.stringify(loader)};
       export const mount = async (_element, options) => {
         globalThis.added = [];
         const wasm = { addFont: (bytes) => globalThis.added.push(new TextDecoder().decode(bytes)) };
         globalThis.missingFont = await loadFonts(wasm, options);
         return { isDirty: () => false };
       };`,
    );
    await writeFile(join(folder, "frame.js"), script);
    const posted: Posted["message"][] = [];
    Object.assign(globalThis, {
      parent: { postMessage: (message: Posted["message"]) => posted.push(message) },
      location: new URL(`${origin}/frame.html?fonts=${encodeURIComponent(JSON.stringify(fonts))}`),
      document: { referrer: `${origin}/page.html`, getElementById: () => ({}) },
      addEventListener: () => {},
    });
    await import(pathToFileURL(join(folder, "frame.js")).href);
    const page = globalThis as unknown as {
      added: string[];
      missingFont: (language: string) => Promise<void>;
    };
    while (!posted.some((message) => message.event === "ready")) await Bun.sleep(5);
    // The font that stays on the page's origin loads; the other is reported.
    expect(page.added).toEqual(["font"]);
    await page.missingFont("ja");
    expect(page.added).toEqual(["font"]);
    const errors = posted.filter((message) => message.event === "fonterror");
    expect(errors).toHaveLength(2);
    expect(errors[0].error).toStartWith(`Could not load the font ${origin}/moved.ttf: `);
    expect(errors[1].error).toStartWith(`Could not load the font ${origin}/moved-cjk.otf: `);
    // The address a font redirected to was never asked.
    expect(followed).toEqual([]);
  } finally {
    site.stop(true);
    elsewhere.stop(true);
  }
});

test("embed() and frame.html integrate ready dirty snapshot, state events and RPC end to end", async () => {
  const saved = {
    parent: (globalThis as Record<string, unknown>).parent,
    location: (globalThis as Record<string, unknown>).location,
    document: (globalThis as Record<string, unknown>).document,
    addEventListener: (globalThis as Record<string, unknown>).addEventListener,
    removeEventListener: (globalThis as Record<string, unknown>).removeEventListener,
  };
  try {
    const hostOrigin = "https://app.test";
    const frameOrigin = "https://frames.test";
    const hostListeners = new Set<Listener>();
    const frameListeners = new Set<Listener>();
    const frameWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== frameOrigin) return;
        frameListeners.forEach((listener) =>
          listener({ source: hostWindow, origin: hostOrigin, data }),
        );
      },
    };
    const hostWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== hostOrigin) return;
        hostListeners.forEach((listener) =>
          listener({ source: frameWindow, origin: frameOrigin, data }),
        );
      },
    };
    const createdFrame = {
      src: "",
      allow: "",
      title: "",
      style: { cssText: "" },
      remove() {},
      contentWindow: frameWindow,
    };
    Object.assign(globalThis, {
      location: { href: `${hostOrigin}/page.html` },
      document: { createElement: () => createdFrame },
      addEventListener: (_: string, listener: Listener) => hostListeners.add(listener),
      removeEventListener: (_: string, listener: Listener) => hostListeners.delete(listener),
    });

    const { embed } = await import("../src/embed.js");
    const dirtyEvents: boolean[] = [];
    const titleEvents: string[] = [];
    let changeCount = 0;
    const editor = embed({ append() {} } as unknown as HTMLElement, {
      frameUrl: `${frameOrigin}/frame.html`,
      onChange: () => changeCount++,
      onDirtyChange: (dirty) => dirtyEvents.push(dirty),
      onTitleChange: (title) => titleEvents.push(title),
    });
    expect(editor.isDirty()).toBe(false);

    const folder = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
    await writeFile(join(folder, "editor.js"), defaultEditorStub(true));
    await writeFile(join(folder, "frame.js"), script);
    Object.assign(globalThis, {
      parent: hostWindow,
      location: new URL(createdFrame.src),
      document: { referrer: `${hostOrigin}/page.html`, getElementById: () => ({}) },
      addEventListener: (_: string, listener: Listener) => frameListeners.add(listener),
    });
    await import(pathToFileURL(join(folder, "frame.js")).href);

    await editor.ready;
    expect(editor.isDirty()).toBe(true);
    expect(dirtyEvents).toEqual([true]);

    const mounted = (globalThis as { mounted?: MountedOptions }).mounted;
    mounted?.onTitleChange?.("Untitled • — ReShiki");
    mounted?.onChange?.();
    mounted?.onDirtyChange?.(false);
    mounted?.onTitleChange?.("Untitled — ReShiki");

    expect(editor.isDirty()).toBe(false);
    expect(dirtyEvents).toEqual([true, false]);
    expect(titleEvents).toEqual(["Untitled • — ReShiki", "Untitled — ReShiki"]);
    expect(changeCount).toBe(1);

    expect(await editor.load("CCO", "smiles")).toEqual({ warnings: ["smiles:CCO"] });
    expect(await editor.save("rsk")).toBe("saved rsk");
    expect(await editor.exportImage("svg")).toBe("image svg");

    editor.destroy();
    expect(editor.isDirty()).toBe(false);
    expect(hostListeners.size).toBe(0);
  } finally {
    Object.assign(globalThis, saved);
  }
});

test("embed() and frame.html integrate tab-safe RPC, edit/undo dirty timing and pre-ready dirty", async () => {
  const saved = {
    parent: (globalThis as Record<string, unknown>).parent,
    location: (globalThis as Record<string, unknown>).location,
    document: (globalThis as Record<string, unknown>).document,
    addEventListener: (globalThis as Record<string, unknown>).addEventListener,
    removeEventListener: (globalThis as Record<string, unknown>).removeEventListener,
    sim: (globalThis as Record<string, unknown>).sim,
  };
  try {
    const hostOrigin = "https://app.test";
    const frameOrigin = "https://frames.test";
    const hostListeners = new Set<Listener>();
    const frameListeners = new Set<Listener>();
    const frameWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== frameOrigin) return;
        frameListeners.forEach((listener) =>
          listener({ source: hostWindow, origin: hostOrigin, data }),
        );
      },
    };
    const hostWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== hostOrigin) return;
        hostListeners.forEach((listener) =>
          listener({ source: frameWindow, origin: frameOrigin, data }),
        );
      },
    };
    const createdFrame = {
      src: "",
      allow: "",
      title: "",
      style: { cssText: "" },
      remove() {},
      contentWindow: frameWindow,
    };
    Object.assign(globalThis, {
      location: { href: `${hostOrigin}/page.html` },
      document: { createElement: () => createdFrame },
      addEventListener: (_: string, listener: Listener) => hostListeners.add(listener),
      removeEventListener: (_: string, listener: Listener) => hostListeners.delete(listener),
    });

    const { embed } = await import("../src/embed.js");
    const dirtyEvents: boolean[] = [];
    const log: string[] = [];
    const tabEvents: string[] = [];
    const editor = embed({ append() {} } as unknown as HTMLElement, {
      frameUrl: `${frameOrigin}/frame.html`,
      onChange: () => log.push(`change:dirty=${editor.isDirty()}`),
      onDirtyChange: (dirty) => {
        dirtyEvents.push(dirty);
        log.push(`dirty:${dirty}:dirty=${editor.isDirty()}`);
      },
      onTabChange: (id) => {
        tabEvents.push(`opt:${id}`);
        log.push(`tab:${id}:dirty=${editor.isDirty()}`);
      },
    });
    const stopTab = editor.onTabChange((id) => tabEvents.push(id));

    const folder = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
    // Stateful stand-in matching Rust's update order: dirty updates first, then
    // onTabChange (on switches) runs before onChange, followed by onDirtyChange.
    await writeFile(
      join(folder, "editor.js"),
      `export const mount = async (_element, options) => {
        let active = "tab-1";
        let dirty = false;
        const docs = new Map([
          ["tab-1", { title: "First", dirty: false, content: "CCO" }],
          ["tab-2", { title: "Second", dirty: false, content: "c1ccccc1" }],
        ]);
        let gate;
        let loadStarted;
        // Pre-ready dirty fired while mount() runs, before ready resolves clean.
        options.onDirtyChange?.(true);
        globalThis.sim = {
          edit(nextDirty) {
            const changed = dirty !== nextDirty;
            dirty = nextDirty;
            docs.get(active).dirty = nextDirty;
            options.onChange?.();
            if (changed) options.onDirtyChange?.(dirty);
          },
          switchTab(id, nextDirty = dirty) {
            const dirtyChanged = dirty !== nextDirty;
            active = id;
            dirty = nextDirty;
            if (!nextDirty) docs.forEach((doc) => { doc.dirty = false; });
            options.onTabChange?.(id);
            options.onChange?.();
            if (dirtyChanged) options.onDirtyChange?.(dirty);
          },
          pauseLoad() {
            const started = new Promise((resolve) => { loadStarted = resolve; });
            const waiting = new Promise((resolve) => { gate = resolve; });
            gate.waiting = waiting;
            return started;
          },
          releaseLoad() { gate?.(); gate = undefined; },
        };
        return {
          isDirty: () => dirty,
          documents: async () =>
            [...docs.entries()].map(([id, d]) => ({
              id, title: d.title, active: id === active, dirty: d.dirty,
            })),
          load: async (data, format = "auto", opts) => {
            if (opts?.document !== undefined && opts.document !== active) {
              throw new Error("Target tab is not active");
            }
            if (gate) {
              loadStarted?.();
              loadStarted = undefined;
              await gate.waiting;
            }
            if (opts?.document !== undefined && opts.document !== active) {
              throw new Error("Target tab changed while loading");
            }
            docs.get(active).content = String(data);
            return { warnings: [format + ":" + active] };
          },
          save: async (format = "rsk", opts) => {
            const id = opts?.document ?? active;
            const doc = docs.get(id);
            if (!doc) throw new Error("Unknown tab " + id);
            return format === "png"
              ? new Uint8Array([137, id.charCodeAt(id.length - 1)])
              : format + ":" + id + ":" + doc.content;
          },
          exportImage: async (format = "svg", opts) => {
            const id = opts?.document ?? active;
            const doc = docs.get(id);
            if (!doc) throw new Error("Unknown tab " + id);
            return format === "png"
              ? new Uint8Array([137, id.charCodeAt(id.length - 1)])
              : format + ":" + id + ":" + doc.content;
          },
        };
      };`,
    );
    await writeFile(join(folder, "frame.js"), script);
    Object.assign(globalThis, {
      parent: hostWindow,
      location: new URL(createdFrame.src),
      document: { referrer: `${hostOrigin}/page.html`, getElementById: () => ({}) },
      addEventListener: (_: string, listener: Listener) => frameListeners.add(listener),
    });
    await import(pathToFileURL(join(folder, "frame.js")).href);

    // Pre-ready dirty never flips isDirty() before ready; ready snapshot is clean.
    await editor.ready;
    expect(editor.isDirty()).toBe(false);
    expect(dirtyEvents).toEqual([]);

    const sim = (
      globalThis as unknown as {
        sim: {
          edit: (nextDirty: boolean) => void;
          switchTab: (id: string, nextDirty?: boolean) => void;
          pauseLoad: () => Promise<void>;
          releaseLoad: () => void;
        };
      }
    ).sim;

    // Combined edit, switch while dirty, undo, and switch+dirty transitions:
    // tab fires before change, then dirty on transitions, with updated isDirty() in each.
    sim.edit(true);
    sim.switchTab("tab-2", true);
    sim.edit(true);
    sim.switchTab("tab-1", false);
    sim.switchTab("tab-2", true);
    sim.edit(false);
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
      "change:dirty=false",
      "dirty:false:dirty=false",
    ]);
    expect(dirtyEvents).toEqual([true, false, true, false]);
    expect(editor.isDirty()).toBe(false);
    sim.switchTab("tab-1", false);
    tabEvents.length = 0;

    // documents() and background save/exportImage.
    expect(await editor.documents()).toEqual([
      { id: "tab-1", title: "First", active: true, dirty: false },
      { id: "tab-2", title: "Second", active: false, dirty: false },
    ]);
    expect(await editor.save("mol", { document: "tab-2" })).toBe("mol:tab-2:c1ccccc1");
    expect(await editor.exportImage("png", { document: "tab-2" })).toEqual(
      new Uint8Array([137, "2".charCodeAt(0)]),
    );
    await expect(editor.save("rsk", { document: "missing" })).rejects.toThrow(
      "Unknown tab missing",
    );

    // Explicit load target must be in front; pending load rejects if active tab changes.
    expect(await editor.load("CC", "smiles", { document: "tab-1" })).toEqual({
      warnings: ["smiles:tab-1"],
    });
    await expect(editor.load("CC", "smiles", { document: "tab-2" })).rejects.toThrow(
      "Target tab is not active",
    );
    const loadEntered = sim.pauseLoad();
    const pending = editor.load("CCC", "smiles", { document: "tab-1" });
    await loadEntered;
    sim.switchTab("tab-2");
    sim.releaseLoad();
    await expect(pending).rejects.toThrow("Target tab changed while loading");

    stopTab();
    sim.switchTab("tab-1");
    expect(tabEvents).toEqual(["opt:tab-2", "tab-2", "opt:tab-1"]);

    editor.destroy();
    await expect(editor.documents()).rejects.toThrow("The editor was removed");
    expect(hostListeners.size).toBe(0);
  } finally {
    Object.assign(globalThis, saved);
  }
});

test("embed() rejects documents() and targeted calls against a legacy frame while allowing untargeted calls", async () => {
  const saved = {
    parent: (globalThis as Record<string, unknown>).parent,
    location: (globalThis as Record<string, unknown>).location,
    document: (globalThis as Record<string, unknown>).document,
    addEventListener: (globalThis as Record<string, unknown>).addEventListener,
    removeEventListener: (globalThis as Record<string, unknown>).removeEventListener,
  };
  try {
    const hostOrigin = "https://app.test";
    const frameOrigin = "https://legacy-frames.test";
    const hostListeners = new Set<Listener>();
    const frameListeners = new Set<Listener>();
    const frameWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== frameOrigin) return;
        frameListeners.forEach((listener) =>
          listener({ source: hostWindow, origin: hostOrigin, data }),
        );
      },
    };
    const hostWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== hostOrigin) return;
        hostListeners.forEach((listener) =>
          listener({ source: frameWindow, origin: frameOrigin, data }),
        );
      },
    };
    const createdFrame = {
      src: "",
      allow: "",
      title: "",
      style: { cssText: "" },
      remove() {},
      contentWindow: frameWindow,
    };
    Object.assign(globalThis, {
      location: { href: `${hostOrigin}/page.html` },
      document: { createElement: () => createdFrame },
      addEventListener: (_: string, listener: Listener) => hostListeners.add(listener),
      removeEventListener: (_: string, listener: Listener) => hostListeners.delete(listener),
    });

    const { embed } = await import("../src/embed.js");
    const editor = embed({ append() {} } as unknown as HTMLElement, {
      frameUrl: `${frameOrigin}/frame.html`,
    });

    // Legacy frame script (matching HEAD frame.html): posts { event: "ready" }
    // without `documents`, ignores unknown methods like `documents`, and calls
    // legacy 2-arg load / 1-arg save / 1-arg exportImage.
    let activeContent = "ORIGINAL";
    const legacyCalls: { method: string; argCount: number }[] = [];
    const legacyMethods = new Set(["load", "save", "exportImage"]);
    const legacyEditor: Record<string, (...args: unknown[]) => Promise<unknown>> = {
      async load(...args: unknown[]) {
        legacyCalls.push({ method: "load", argCount: args.length });
        activeContent = String(args[0]);
        return { warnings: [`legacy:${args[1]}`] };
      },
      async save(...args: unknown[]) {
        legacyCalls.push({ method: "save", argCount: args.length });
        return `${args[0]}:${activeContent}`;
      },
      async exportImage(...args: unknown[]) {
        legacyCalls.push({ method: "exportImage", argCount: args.length });
        return `img:${args[0]}:${activeContent}`;
      },
    };
    frameListeners.add(async ({ source, origin, data }) => {
      const msg = data as { id?: number; method?: string; args?: unknown[] };
      if (source !== hostWindow || origin !== hostOrigin || !legacyMethods.has(msg?.method ?? "")) {
        return;
      }
      const result = await legacyEditor[msg.method!](...(msg.args ?? []));
      hostWindow.postMessage({ id: msg.id, result }, hostOrigin);
    });
    hostWindow.postMessage({ event: "ready" }, hostOrigin);

    await editor.ready;
    expect(editor.isDirty()).toBe(false);

    // documents() and targeted calls reject immediately without replacing the active drawing.
    await expect(editor.documents()).rejects.toThrow(
      "The editor frame does not support the document API",
    );
    await expect(editor.load("OVERWRITTEN", "smiles", { document: "tab-2" })).rejects.toThrow(
      "The editor frame does not support the document API",
    );
    await expect(editor.save("rsk", { document: "tab-2" })).rejects.toThrow(
      "The editor frame does not support the document API",
    );
    await expect(editor.exportImage("svg", { document: "tab-2" })).rejects.toThrow(
      "The editor frame does not support the document API",
    );
    expect(activeContent).toBe("ORIGINAL");
    expect(legacyCalls).toEqual([]);

    // Legacy untargeted calls continue to work with legacy arity.
    expect(await editor.save("rsk")).toBe("rsk:ORIGINAL");
    expect(await editor.load("CCO", "smiles")).toEqual({ warnings: ["legacy:smiles"] });
    expect(await editor.exportImage("svg")).toBe("img:svg:CCO");
    expect(legacyCalls).toEqual([
      { method: "save", argCount: 1 },
      { method: "load", argCount: 2 },
      { method: "exportImage", argCount: 1 },
    ]);

    editor.destroy();
    expect(hostListeners.size).toBe(0);
  } finally {
    Object.assign(globalThis, saved);
  }
});

test("frame.html registers hooks only when opted in and filters hook replies by origin and source", async () => {
  const withoutHooks = await run("https://frames.test/frame.html", "https://app.test");
  expect(withoutHooks.mounted?.onSave).toBeUndefined();
  expect(withoutHooks.mounted?.onOpen).toBeUndefined();

  const { posted, listeners, parent, mounted } = await run(
    "https://frames.test/frame.html?name=aspirin.rsk&hooks=save,open",
    "https://app.test",
  );
  expect(mounted?.name).toBe("aspirin.rsk");
  expect(typeof mounted?.onSave).toBe("function");
  expect(typeof mounted?.onOpen).toBe("function");
  expect(posted[0]).toEqual({
    message: {
      event: "ready",
      dirty: false,
      documents: true,
      markSaved: true,
      name: true,
      protectUnsaved: true,
      undo: true,
      redo: true,
      focus: true,
      readOnly: false,
      theme: false,
      hooks: { save: true, open: true, xtb: false },
    },
    origin: "https://app.test",
  });

  const savePromise = mounted!.onSave!("rsk", new Uint8Array([7, 8]), {
    saveAs: true,
    name: "aspirin.rsk",
    document: "tab-1",
    revision: "rev-1",
  });
  const saveMsg = posted[1];
  expect(saveMsg.origin).toBe("https://app.test");
  expect(saveMsg.message).toMatchObject({
    hook: "save",
    format: "rsk",
    bytes: new Uint8Array([7, 8]),
    details: { saveAs: true, name: "aspirin.rsk", document: "tab-1", revision: "rev-1" },
  });
  // Forged replies from another source or origin are ignored.
  await listeners[0]({
    source: {},
    origin: "https://app.test",
    data: { hookId: saveMsg.message.hookId, result: false },
  });
  await listeners[0]({
    source: parent,
    origin: "https://evil.test",
    data: { hookId: saveMsg.message.hookId, result: false },
  });
  await listeners[0]({
    source: parent,
    origin: "https://app.test",
    data: { hookId: saveMsg.message.hookId, result: true },
  });
  expect(await savePromise).toBe(true);
});

test("embed() and frame.html integrate name, markSaved, onChange detail and onSave/onOpen hooks end to end", async () => {
  const saved = {
    parent: (globalThis as Record<string, unknown>).parent,
    location: (globalThis as Record<string, unknown>).location,
    document: (globalThis as Record<string, unknown>).document,
    addEventListener: (globalThis as Record<string, unknown>).addEventListener,
    removeEventListener: (globalThis as Record<string, unknown>).removeEventListener,
  };
  try {
    const hostOrigin = "https://app.test";
    const frameOrigin = "https://frames.test";
    const hostListeners = new Set<Listener>();
    const frameListeners = new Set<Listener>();
    const frameWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== frameOrigin) return;
        frameListeners.forEach((listener) =>
          listener({ source: hostWindow, origin: hostOrigin, data }),
        );
      },
    };
    const hostWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== hostOrigin) return;
        hostListeners.forEach((listener) =>
          listener({ source: frameWindow, origin: frameOrigin, data }),
        );
      },
    };
    const createdFrame = {
      src: "",
      allow: "",
      title: "",
      style: { cssText: "" },
      remove() {},
      contentWindow: frameWindow,
    };
    Object.assign(globalThis, {
      location: { href: `${hostOrigin}/page.html` },
      document: { createElement: () => createdFrame },
      addEventListener: (_: string, listener: Listener) => hostListeners.add(listener),
      removeEventListener: (_: string, listener: Listener) => hostListeners.delete(listener),
    });

    const { embed } = await import("../src/embed.js");
    const changeDetails: unknown[] = [];
    const savedPayloads: unknown[] = [];
    let saveMode: "ok" | "cancel" | "reject" = "ok";
    let openMode: "ok" | "cancel" | "reject" = "ok";
    const editor = embed({ append() {} } as unknown as HTMLElement, {
      frameUrl: `${frameOrigin}/frame.html`,
      name: "caffeine.rsk",
      onChange: (detail) => changeDetails.push({ detail, dirty: editor.isDirty() }),
      onSave: async (format, bytes, details) => {
        savedPayloads.push({ format, bytes: Array.from(bytes), details });
        if (saveMode === "cancel") return false;
        if (saveMode === "reject") throw new Error("backend down");
        return true;
      },
      onOpen: async () => {
        if (openMode === "cancel") return null;
        if (openMode === "reject") throw new Error("picker failed");
        return { data: "CCO", format: "smiles", name: "ethanol.smi" };
      },
    });

    const folder = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
    await writeFile(
      join(folder, "editor.js"),
      `export const mount = async (_element, options) => {
        globalThis.mounted = options;
        let dirty = false;
        let rev = 1;
        let title = options.name ?? "Untitled";
        return {
          isDirty: () => dirty,
          documents: async () => [{ id: "tab-1", title, active: true, dirty, revision: "rev-" + rev }],
          load: async (_data, _format, opts) => {
            if (opts?.name) title = opts.name;
            rev += 1;
            dirty = false;
            options.onChange?.({ source: "host", revision: "rev-" + rev, document: "tab-1" });
            return { warnings: [] };
          },
          save: async () => "saved",
          exportImage: async () => "<svg/>",
          markSaved: async (opts) => {
            if (opts?.revision && opts.revision !== "rev-" + rev) {
              throw new Error("Stale revision");
            }
            dirty = false;
            options.onDirtyChange?.(false);
          },
        };
      };`,
    );
    await writeFile(join(folder, "frame.js"), script);
    Object.assign(globalThis, {
      parent: hostWindow,
      location: new URL(createdFrame.src),
      document: { referrer: `${hostOrigin}/page.html`, getElementById: () => ({}) },
      addEventListener: (_: string, listener: Listener) => frameListeners.add(listener),
    });
    await import(pathToFileURL(join(folder, "frame.js")).href);

    await editor.ready;
    expect(await editor.documents()).toEqual([
      { id: "tab-1", title: "caffeine.rsk", active: true, dirty: false, revision: "rev-1" },
    ]);

    await editor.load("CCO", "smiles", { name: "ethanol.smi" });
    expect(changeDetails).toEqual([
      { detail: { source: "host", revision: "rev-2", document: "tab-1" }, dirty: false },
    ]);
    await editor.markSaved({ document: "tab-1", revision: "rev-2" });
    await expect(editor.markSaved({ document: "tab-1", revision: "rev-1" })).rejects.toThrow(
      "Stale revision",
    );

    const mounted = (globalThis as { mounted?: MountedOptions }).mounted!;
    const details = { saveAs: false, name: "ethanol.smi", document: "tab-1", revision: "rev-2" };
    expect(await mounted.onSave!("rsk", new Uint8Array([10, 20]), details)).toBe(true);
    expect(savedPayloads).toEqual([{ format: "rsk", bytes: [10, 20], details }]);
    saveMode = "cancel";
    expect(await mounted.onSave!("rsk", new Uint8Array([30]), { ...details, saveAs: true })).toBe(
      false,
    );
    saveMode = "reject";
    await expect(mounted.onSave!("rsk", new Uint8Array([40]), details)).rejects.toThrow(
      "backend down",
    );

    expect(await mounted.onOpen!()).toEqual({
      data: new TextEncoder().encode("CCO"),
      format: "smiles",
      name: "ethanol.smi",
    });
    openMode = "cancel";
    expect(await mounted.onOpen!()).toBeNull();
    openMode = "reject";
    await expect(mounted.onOpen!()).rejects.toThrow("picker failed");

    editor.destroy();
    expect(hostListeners.size).toBe(0);
  } finally {
    Object.assign(globalThis, saved);
  }
});

test("frame.html reports fatal crash to pinned parent, rejects pending hooks and ignores post-crash events", async () => {
  const { posted, listeners, parent, mounted } = await run(
    "https://frames.test/frame.html?hooks=save,open",
    "https://app.test",
  );
  expect(typeof mounted?.onCrash).toBe("function");

  // Recoverable font error is distinct from crash and does not reject hooks.
  const savePromise = mounted!.onSave!("rsk", new Uint8Array([1, 2]), {
    saveAs: false,
    name: "a.rsk",
    document: "tab-1",
    revision: "rev-1",
  });
  const openPromise = mounted!.onOpen!();
  mounted?.onError?.(new Error("font missing"));
  expect(posted.at(-1)).toEqual({
    message: { event: "fonterror", error: "font missing" },
    origin: "https://app.test",
  });

  // Fatal crash posts once to pinned embedder and rejects every pending hook.
  const saveError = savePromise.catch((error: unknown) => error);
  const openError = openPromise.catch((error: unknown) => error);
  mounted?.onCrash?.(new Error("WebAssembly panicked"));
  expect(await saveError).toMatchObject({ message: "WebAssembly panicked" });
  expect(await openError).toMatchObject({ message: "WebAssembly panicked" });

  const crashMessages = posted.filter(({ message }) => message.event === "crash");
  expect(crashMessages).toEqual([
    { message: { event: "crash", error: "WebAssembly panicked" }, origin: "https://app.test" },
  ]);

  // Duplicate crash and late callbacks do not post again.
  const countAfterCrash = posted.length;
  mounted?.onCrash?.(new Error("second crash"));
  mounted?.onChange?.({ source: "user", revision: "rev-2", document: "tab-1" });
  mounted?.onDirtyChange?.(false);
  mounted?.onTitleChange?.("Late");
  mounted?.onTabChange?.("tab-2");
  mounted?.onError?.(new Error("late font"));
  expect(posted).toHaveLength(countAfterCrash);

  // Subsequent hook calls reject immediately without posting.
  await expect(mounted!.onOpen!()).rejects.toThrow("WebAssembly panicked");
  expect(posted).toHaveLength(countAfterCrash);

  // Incoming RPC after crash replies with the crash error to pinned parent only.
  await listeners[0]({
    source: parent,
    origin: "https://evil.test",
    data: { id: 40, method: "save", args: ["rsk"] },
  });
  expect(posted).toHaveLength(countAfterCrash);
  await listeners[0]({
    source: parent,
    origin: "https://app.test",
    data: { id: 41, method: "save", args: ["rsk"] },
  });
  expect(posted.at(-1)).toEqual({
    message: { id: 41, error: "WebAssembly panicked" },
    origin: "https://app.test",
  });
});

test("startup crash in frame.html posts crash once without error or ready", async () => {
  const { posted } = await run("https://frames.test/frame.html", "https://app.test", {
    editorModule: `export const mount = async (_element, options) => {
      options.onCrash?.(new Error("startup panic"));
      throw new Error("startup panic");
    };`,
  });
  expect(posted).toEqual([
    { message: { event: "crash", error: "startup panic" }, origin: "https://app.test" },
  ]);
});

test("embed() and frame.html integrate crash reporting, dirty preservation, and iframe replacement end to end", async () => {
  const saved = {
    parent: (globalThis as Record<string, unknown>).parent,
    location: (globalThis as Record<string, unknown>).location,
    document: (globalThis as Record<string, unknown>).document,
    addEventListener: (globalThis as Record<string, unknown>).addEventListener,
    removeEventListener: (globalThis as Record<string, unknown>).removeEventListener,
  };
  try {
    const hostOrigin = "https://app.test";
    const frameOrigin = "https://frames.test";
    const hostListeners = new Set<Listener>();
    const children: unknown[] = [];
    const container = {
      append(node: unknown) {
        children.push(node);
      },
    } as unknown as HTMLElement;

    const mountFrameEnv = async (editorModule: string) => {
      const frameListeners = new Set<Listener>();
      const frameWindow = {
        postMessage(data: unknown, targetOrigin: string) {
          if (targetOrigin !== frameOrigin) return;
          frameListeners.forEach((listener) =>
            listener({ source: hostWindow, origin: hostOrigin, data }),
          );
        },
      };
      const hostWindow = {
        postMessage(data: unknown, targetOrigin: string) {
          if (targetOrigin !== hostOrigin) return;
          hostListeners.forEach((listener) =>
            listener({ source: frameWindow, origin: frameOrigin, data }),
          );
        },
      };
      const createdFrame = {
        src: "",
        allow: "",
        title: "",
        style: { cssText: "" },
        remove() {
          const idx = children.indexOf(createdFrame);
          if (idx >= 0) children.splice(idx, 1);
        },
        contentWindow: frameWindow,
      };
      Object.assign(globalThis, {
        location: { href: `${hostOrigin}/page.html` },
        document: { createElement: () => createdFrame },
        addEventListener: (_: string, listener: Listener) => hostListeners.add(listener),
        removeEventListener: (_: string, listener: Listener) => hostListeners.delete(listener),
      });
      const startFrame = async () => {
        const folder = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
        await writeFile(join(folder, "editor.js"), editorModule);
        await writeFile(join(folder, "frame.js"), script);
        Object.assign(globalThis, {
          parent: hostWindow,
          location: new URL(createdFrame.src),
          document: { referrer: `${hostOrigin}/page.html`, getElementById: () => ({}) },
          addEventListener: (_: string, listener: Listener) => frameListeners.add(listener),
        });
        await import(pathToFileURL(join(folder, "frame.js")).href);
      };
      return { createdFrame, startFrame };
    };

    const { embed } = await import("../src/embed.js");
    const firstEnv = await mountFrameEnv(
      `export const mount = async (_element, options) => {
        globalThis.mounted = options;
        return {
          isDirty: () => true,
          save: () => new Promise(() => {}),
        };
      };`,
    );
    const crashes: Error[] = [];
    const dirtyAtCrash: boolean[] = [];
    let resolveHostSave!: (value: boolean) => void;
    const editor1 = embed(container, {
      frameUrl: `${frameOrigin}/frame.html`,
      onCrash: (error) => {
        crashes.push(error);
        dirtyAtCrash.push(editor1.isDirty());
      },
      onSave: () => new Promise<boolean>((resolve) => (resolveHostSave = resolve)),
    });
    await firstEnv.startFrame();
    await editor1.ready;
    expect(editor1.isDirty()).toBe(true);
    expect(children).toHaveLength(1);

    const mounted1 = (globalThis as { mounted?: MountedOptions }).mounted!;
    const pendingRpc = editor1.save("rsk");
    const pendingFrameHook = mounted1.onSave!("rsk", new Uint8Array([1]), {
      saveAs: false,
      name: "a.rsk",
      document: "tab-1",
      revision: "rev-1",
    });

    const rpcError = pendingRpc.catch((error: unknown) => error);
    const hookError = pendingFrameHook.catch((error: unknown) => error);
    mounted1.onCrash?.(new Error("fatal wasm trap"));
    expect(await rpcError).toMatchObject({ message: "fatal wasm trap" });
    expect(await hookError).toMatchObject({ message: "fatal wasm trap" });
    await expect(editor1.save("rsk")).rejects.toThrow("fatal wasm trap");
    expect(crashes).toHaveLength(1);
    expect(crashes[0].name).toBe("ReshikiCrashError");
    expect(dirtyAtCrash).toEqual([true]);
    expect(editor1.isDirty()).toBe(true);
    expect(children).toHaveLength(0);
    expect(hostListeners.size).toBe(0);

    // Resolving an in-flight host save hook after crash does not throw or leak.
    resolveHostSave(true);
    await new Promise((resolve) => setTimeout(resolve, 0));

    // Explicit destroy clears dirty, and a replacement iframe mounts cleanly.
    editor1.destroy();
    expect(editor1.isDirty()).toBe(false);

    const secondEnv = await mountFrameEnv(defaultEditorStub(false));
    const editor2 = embed(container, { frameUrl: `${frameOrigin}/frame.html` });
    await secondEnv.startFrame();
    await editor2.ready;
    expect(children).toHaveLength(1);
    expect(await editor2.save("rsk")).toBe("saved rsk");
    editor2.destroy();
    expect(children).toHaveLength(0);
    expect(hostListeners.size).toBe(0);
  } finally {
    Object.assign(globalThis, saved);
  }
});

test("frame script in same-origin srcdoc mode reads data-options/data-parent, fills via CSSOM, and enforces origin checks", async () => {
  const saved = {
    parent: (globalThis as Record<string, unknown>).parent,
    location: (globalThis as Record<string, unknown>).location,
    origin: (globalThis as Record<string, unknown>).origin,
    document: (globalThis as Record<string, unknown>).document,
    addEventListener: (globalThis as Record<string, unknown>).addEventListener,
  };
  try {
    const folder = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
    await writeFile(join(folder, "editor.js"), defaultEditorStub(false));
    await writeFile(join(folder, "frame.js"), script);
    const posted: Posted[] = [];
    const listeners: Listener[] = [];
    const parent = {
      postMessage: (message: Posted["message"], origin: string) => posted.push({ message, origin }),
    };
    const htmlStyle: Record<string, string> = {};
    const bodyStyle: Record<string, string> = {};
    const editorStyle: Record<string, string> = {};
    const options = new URLSearchParams({
      name: "aspirin.rsk",
      hooks: "save,open",
      fonts: JSON.stringify({
        fonts: [
          "https://app.test/fonts/page.ttf",
          "https://cdn.test/assets/bundled.ttf",
          "https://evil.test/steal.ttf",
        ],
        cjkFont: "https://evil.test/cjk.otf",
      }),
    });
    const runtimeAttrs: Record<string, string> = {
      src: "https://cdn.test/assets/frame-abc.js",
      "data-options": `?${options.toString()}`,
      "data-parent": "https://app.test",
    };
    Object.assign(globalThis, {
      parent,
      origin: "https://app.test",
      // Same-origin srcdoc has location.origin === "null" and location.search === "".
      location: new URL("about:srcdoc"),
      document: {
        referrer: "",
        documentElement: { style: htmlStyle },
        body: { style: bodyStyle },
        getElementById: (id: string) =>
          id === "reshiki-runtime"
            ? { id, getAttribute: (name: string) => runtimeAttrs[name] ?? null }
            : id === "editor"
              ? { style: editorStyle }
              : null,
      },
      addEventListener: (_: string, listener: Listener) => listeners.push(listener),
    });

    await import(pathToFileURL(join(folder, "frame.js")).href);
    await new Promise((resolve) => setTimeout(resolve, 0));

    // CSSOM fills html, body, and #editor without needing inline styles.
    for (const style of [htmlStyle, bodyStyle, editorStyle]) {
      expect(style).toEqual({
        margin: "0",
        width: "100%",
        height: "100%",
        overflow: "hidden",
      });
    }

    const mounted = (globalThis as { mounted?: MountedOptions }).mounted!;
    expect(mounted.name).toBe("aspirin.rsk");
    expect(mounted.fonts).toEqual([
      "https://app.test/fonts/page.ttf",
      "https://cdn.test/assets/bundled.ttf",
    ]);
    expect(mounted.cjkFont).toBe(false);
    expect(typeof mounted.onSave).toBe("function");
    expect(typeof mounted.onOpen).toBe("function");

    // Ready and font refusals are posted only to the trusted parent origin, never "null".
    expect(posted.every(({ origin }) => origin === "https://app.test")).toBeTrue();
    expect(posted.filter(({ message }) => message.event === "fonterror")).toHaveLength(2);
    expect(posted.at(-1)).toEqual({
      message: {
        event: "ready",
        dirty: false,
        documents: true,
        markSaved: true,
        name: true,
        protectUnsaved: true,
        undo: true,
        redo: true,
        focus: true,
        readOnly: false,
        theme: false,
        hooks: { save: true, open: true, xtb: false },
      },
      origin: "https://app.test",
    });

    // Rejects messages with "null" origin, wrong origin, or wrong source; accepts trusted parent.
    const beforeCalls = posted.length;
    await listeners[0]({
      source: parent,
      origin: "null",
      data: { id: 1, method: "save", args: ["rsk"] },
    });
    await listeners[0]({
      source: parent,
      origin: "https://evil.test",
      data: { id: 2, method: "save", args: ["rsk"] },
    });
    await listeners[0]({
      source: {},
      origin: "https://app.test",
      data: { id: 3, method: "save", args: ["rsk"] },
    });
    expect(posted).toHaveLength(beforeCalls);

    await listeners[0]({
      source: parent,
      origin: "https://app.test",
      data: { id: 4, method: "save", args: ["rsk"] },
    });
    expect(posted.at(-1)).toEqual({
      message: { id: 4, result: "saved rsk" },
      origin: "https://app.test",
    });
  } finally {
    Object.assign(globalThis, saved);
  }
});

test("srcdoc frame falls back to window.origin when data-parent is absent and refuses opaque or mismatched origins", async () => {
  const saved = {
    parent: (globalThis as Record<string, unknown>).parent,
    location: (globalThis as Record<string, unknown>).location,
    origin: (globalThis as Record<string, unknown>).origin,
    document: (globalThis as Record<string, unknown>).document,
    addEventListener: (globalThis as Record<string, unknown>).addEventListener,
  };
  try {
    // 1. Same-origin srcdoc without data-parent uses window.origin.
    const folder1 = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
    await writeFile(join(folder1, "editor.js"), defaultEditorStub(false));
    await writeFile(join(folder1, "frame.js"), script);
    const posted1: Posted[] = [];
    Object.assign(globalThis, {
      parent: {
        postMessage: (message: Posted["message"], origin: string) =>
          posted1.push({ message, origin }),
      },
      origin: "https://app.test",
      location: new URL("about:srcdoc"),
      document: {
        referrer: "",
        getElementById: (id: string) =>
          id === "reshiki-runtime"
            ? {
                id,
                getAttribute: (name: string) =>
                  name === "data-options"
                    ? ""
                    : name === "src"
                      ? "https://app.test/frame.js"
                      : null,
              }
            : {},
      },
      addEventListener: () => {},
    });
    await import(pathToFileURL(join(folder1, "frame.js")).href);
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(posted1).toHaveLength(1);
    expect(posted1[0].origin).toBe("https://app.test");

    // 2. Opaque ("null") or wildcard ("*") or mismatched data-parent never posts or answers.
    for (const [winOrigin, dataParent] of [
      ["null", "null"],
      ["null", "*"],
      ["https://evil.test", "https://app.test"],
    ]) {
      const folder = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
      await writeFile(join(folder, "editor.js"), defaultEditorStub(false));
      await writeFile(join(folder, "frame.js"), script);
      const posted: Posted[] = [];
      const listeners: Listener[] = [];
      const parent = {
        postMessage: (message: Posted["message"], origin: string) =>
          posted.push({ message, origin }),
      };
      Object.assign(globalThis, {
        parent,
        origin: winOrigin,
        location: new URL("about:srcdoc"),
        document: {
          referrer: "",
          getElementById: (id: string) =>
            id === "reshiki-runtime"
              ? {
                  id,
                  getAttribute: (name: string) =>
                    name === "data-parent" ? dataParent : name === "data-options" ? "" : null,
                }
              : {},
        },
        addEventListener: (_: string, listener: Listener) => listeners.push(listener),
      });
      await import(pathToFileURL(join(folder, "frame.js")).href);
      await new Promise((resolve) => setTimeout(resolve, 0));
      await listeners[0]({
        source: parent,
        origin: "null",
        data: { id: 1, method: "save", args: ["rsk"] },
      });
      await listeners[0]({
        source: parent,
        origin: "https://app.test",
        data: { id: 2, method: "save", args: ["rsk"] },
      });
      expect(posted).toEqual([]);
    }
  } finally {
    Object.assign(globalThis, saved);
  }
});

test("default embed() srcdoc and frame script integrate end to end without frameUrl", async () => {
  const saved = {
    parent: (globalThis as Record<string, unknown>).parent,
    location: (globalThis as Record<string, unknown>).location,
    origin: (globalThis as Record<string, unknown>).origin,
    document: (globalThis as Record<string, unknown>).document,
    addEventListener: (globalThis as Record<string, unknown>).addEventListener,
    removeEventListener: (globalThis as Record<string, unknown>).removeEventListener,
  };
  try {
    const hostOrigin = "https://app.test";
    const hostListeners = new Set<Listener>();
    const frameListeners = new Set<Listener>();
    const frameWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== hostOrigin) return;
        frameListeners.forEach((listener) =>
          listener({ source: hostWindow, origin: hostOrigin, data }),
        );
      },
    };
    const hostWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== hostOrigin) return;
        hostListeners.forEach((listener) =>
          listener({ source: frameWindow, origin: hostOrigin, data }),
        );
      },
    };
    const createdFrame = {
      src: "",
      srcdoc: "",
      allow: "",
      title: "",
      style: { cssText: "" },
      remove() {},
      contentWindow: frameWindow,
    };
    Object.assign(globalThis, {
      location: { href: `${hostOrigin}/page.html` },
      document: { createElement: () => createdFrame },
      addEventListener: (kind: string, listener: Listener) => {
        if (kind === "message") hostListeners.add(listener);
      },
      removeEventListener: (kind: string, listener: Listener) => {
        if (kind === "message") hostListeners.delete(listener);
      },
    });

    const { embed } = await import("../src/embed.js");
    const crashes: Error[] = [];
    const editor = embed({ append() {} } as unknown as HTMLElement, {
      name: "benzene.rsk",
      fonts: ["/fonts/custom.ttf"],
      onSave: async () => true,
      onOpen: async () => ({ data: "CCO", format: "smiles", name: "ethanol.smi" }),
      onCrash: (error) => crashes.push(error),
    });
    expect(createdFrame.src).toBe("");
    expect(createdFrame.srcdoc).toContain('<div id="editor"></div>');

    const unescapeAttr = (value: string) =>
      value
        .replaceAll("&gt;", ">")
        .replaceAll("&lt;", "<")
        .replaceAll("&quot;", '"')
        .replaceAll("&amp;", "&");
    const scriptMatch = /<script\b([^>]*)><\/script>/.exec(createdFrame.srcdoc);
    expect(scriptMatch).not.toBeNull();
    const attrs: Record<string, string> = {};
    for (const [, key, value] of scriptMatch![1].matchAll(/([a-z-]+)="([^"]*)"/g)) {
      attrs[key] = unescapeAttr(value);
    }
    expect(attrs["data-parent"]).toBe(hostOrigin);

    const folder = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
    await writeFile(join(folder, "editor.js"), defaultEditorStub(false));
    await writeFile(join(folder, "frame.js"), script);
    Object.assign(globalThis, {
      parent: hostWindow,
      origin: hostOrigin,
      location: new URL("about:srcdoc"),
      document: {
        referrer: "",
        getElementById: (id: string) =>
          id === "reshiki-runtime"
            ? { id, getAttribute: (name: string) => attrs[name] ?? null }
            : {},
      },
      addEventListener: (_: string, listener: Listener) => frameListeners.add(listener),
    });
    await import(pathToFileURL(join(folder, "frame.js")).href);

    await editor.ready;
    expect(await editor.documents()).toEqual([
      { id: "tab-1", title: "benzene.rsk", active: true, dirty: false, revision: "rev-1" },
    ]);
    expect(await editor.save("rsk")).toBe("saved rsk");
    const mounted = (globalThis as { mounted?: MountedOptions }).mounted!;
    expect(mounted.fonts).toEqual(["https://app.test/fonts/custom.ttf"]);
    expect(
      await mounted.onSave!("rsk", new Uint8Array([1]), {
        saveAs: false,
        name: "benzene.rsk",
        document: "tab-1",
        revision: "rev-1",
      }),
    ).toBe(true);
    expect(await mounted.onOpen!()).toEqual({
      data: new TextEncoder().encode("CCO"),
      format: "smiles",
      name: "ethanol.smi",
    });

    mounted.onCrash?.(new Error("srcdoc panic"));
    expect(crashes).toHaveLength(1);
    expect(crashes[0].message).toBe("srcdoc panic");
    editor.destroy();
    expect(hostListeners.size).toBe(0);
  } finally {
    Object.assign(globalThis, saved);
  }
});

test("real src/frame.html bundles cleanly with scripts/build-frame.mjs into standalone dist/frame.js", async () => {
  const tempRoot = await mkdtemp(join(tmpdir(), "reshiki-real-frame-build-"));
  try {
    await cp(join(import.meta.dir, "../src"), join(tempRoot, "src"), { recursive: true });
    await mkdir(join(tempRoot, "dist/editor"), { recursive: true });
    await mkdir(join(tempRoot, "dist/worker"), { recursive: true });
    await writeFile(
      join(tempRoot, "dist/editor/reshiki.js"),
      `export default async function init() {}
export const setWorker = () => {};
export const addFont = () => {};
export const isDirty = () => false;
export const mount = async () => {};
export const destroy = () => {};
export const load = async () => ({ warnings: [], free() {} });
export const save = async () => new Uint8Array();
export const documents = async () => "[]";
export const markSaved = async () => {};
export const undo = async () => {};
export const redo = async () => {};
export const hostControlsVersion = () => 1;
export const onChange = () => {};
export const onDirtyChange = () => {};
export const onTitleChange = () => {};
export const onTabChange = () => {};
export const onCrash = () => {};
export const onSave = () => {};
export const onOpen = () => {};
`,
    );
    await writeFile(
      join(tempRoot, "dist/worker/reshiki_web_worker.js"),
      `export default async function init() {}
export const run = async () => new Uint8Array();
`,
    );
    const built = Bun.spawnSync([
      "bun",
      join(import.meta.dir, "../scripts/build-frame.mjs"),
      tempRoot,
    ]);
    expect(built.stderr.toString()).toBe("");
    expect(built.exitCode).toBe(0);
    const bundled = await readFile(join(tempRoot, "dist/frame.js"), "utf8");
    expect(bundled).not.toMatch(/\bimport\s*\(|\bimport\s*["'`]|\bfrom\s*["'`]/);
    expect(bundled).toContain("reshiki-runtime");
  } finally {
    await rm(tempRoot, { recursive: true, force: true });
  }
});

test("embed() and frame.html integrate readOnly, theme, protectUnsaved, undo, redo and focus end to end", async () => {
  const saved = {
    parent: (globalThis as Record<string, unknown>).parent,
    location: (globalThis as Record<string, unknown>).location,
    origin: (globalThis as Record<string, unknown>).origin,
    document: (globalThis as Record<string, unknown>).document,
    focus: (globalThis as Record<string, unknown>).focus,
    addEventListener: (globalThis as Record<string, unknown>).addEventListener,
    removeEventListener: (globalThis as Record<string, unknown>).removeEventListener,
    actions: (globalThis as Record<string, unknown>).actions,
  };
  try {
    const hostOrigin = "https://app.test";
    const frameOrigin = "https://frames.test";
    const hostListeners = new Set<Listener>();
    const frameListeners = new Set<Listener>();
    const frameWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== frameOrigin) return;
        frameListeners.forEach((listener) =>
          listener({ source: hostWindow, origin: hostOrigin, data }),
        );
      },
    };
    const hostWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin !== hostOrigin) return;
        hostListeners.forEach((listener) =>
          listener({ source: frameWindow, origin: frameOrigin, data }),
        );
      },
    };
    const frameFocusCalls: unknown[][] = [];
    const createdFrame = {
      src: "",
      srcdoc: "",
      allow: "",
      title: "",
      style: { cssText: "" },
      focus(...args: unknown[]) {
        frameFocusCalls.push(args);
      },
      remove() {},
      contentWindow: frameWindow,
    };
    Object.assign(globalThis, {
      location: { href: `${hostOrigin}/page.html` },
      document: { createElement: () => createdFrame },
      addEventListener: (_: string, listener: Listener) => hostListeners.add(listener),
      removeEventListener: (_: string, listener: Listener) => hostListeners.delete(listener),
    });

    const { embed } = await import("../src/embed.js");
    const editor = embed({ append() {} } as unknown as HTMLElement, {
      frameUrl: `${frameOrigin}/frame.html`,
      readOnly: true,
      theme: "dark",
    });

    const folder = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
    await writeFile(join(folder, "editor.js"), defaultEditorStub(false));
    await writeFile(join(folder, "frame.js"), script);
    let frameWindowFocused = 0;
    Object.assign(globalThis, {
      parent: hostWindow,
      location: new URL(createdFrame.src),
      document: { referrer: `${hostOrigin}/page.html`, getElementById: () => ({}) },
      focus: () => (frameWindowFocused += 1),
      actions: [],
      addEventListener: (_: string, listener: Listener) => frameListeners.add(listener),
    });
    await import(pathToFileURL(join(folder, "frame.js")).href);

    await editor.ready;
    const mounted = (globalThis as { mounted?: MountedOptions }).mounted!;
    expect(mounted.readOnly).toBe(true);
    expect(mounted.theme).toBe("dark");

    expect(await editor.load("CCO", "smiles", { protectUnsaved: true })).toEqual({
      warnings: ["smiles:CCO!protect"],
    });
    await editor.undo();
    await editor.redo();
    await editor.focus({ preventScroll: true });
    expect(frameFocusCalls).toEqual([[{ preventScroll: true }]]);
    expect(frameWindowFocused).toBe(1);
    expect((globalThis as { actions?: unknown[] }).actions).toEqual([
      "undo",
      "redo",
      ["focus", { preventScroll: true }],
    ]);

    editor.destroy();
    expect(hostListeners.size).toBe(0);
  } finally {
    Object.assign(globalThis, saved);
  }
});

test("new frame.html paired with old editor.js fails closed on readOnly, theme and protectUnsaved", async () => {
  // Old editor.js: has load/save/documents/markSaved/destroy, ignores readOnly/theme, sets no capabilities.
  const oldEditorModule = `export const mount = async (_element, options) => {
    globalThis.mounted = options;
    globalThis.destroyed = 0;
    return {
      isDirty: () => false,
      documents: async () => [],
      markSaved: async () => {},
      load: async () => ({ warnings: [] }),
      save: async () => "saved",
      exportImage: async () => "<svg/>",
      destroy: () => { globalThis.destroyed += 1; },
    };
  };`;

  // 1. Ordinary mount succeeds, but advertises false for all new capabilities (never via load existence).
  const ordinary = await run("https://frames.test/frame.html", "https://app.test", {
    editorModule: oldEditorModule,
  });
  expect(ordinary.posted).toEqual([
    {
      message: {
        event: "ready",
        dirty: false,
        documents: true,
        markSaved: true,
        name: true,
        protectUnsaved: false,
        undo: false,
        redo: false,
        focus: false,
        readOnly: false,
        theme: false,
        hooks: { save: false, open: false, xtb: false },
      },
      origin: "https://app.test",
    },
  ]);

  // 2. Requesting readOnly, theme, or xtb against old editor.js destroys the unsafe mount and posts error (never ready).
  for (const [query, missing] of [
    ["?readOnly=true", "readOnly"],
    ["?theme=dark", "theme"],
    ["?hooks=xtb", "xtb"],
  ]) {
    const failed = await run(`https://frames.test/frame.html${query}`, "https://app.test", {
      editorModule: oldEditorModule,
    });
    expect((globalThis as { destroyed?: number }).destroyed).toBe(1);
    expect(failed.posted).toHaveLength(1);
    expect(failed.posted[0].message.event).toBe("error");
    expect(failed.posted[0].message.error).toContain(`does not support ${missing}`);
  }
});

test("embed() and frame.html integrate opt-in xtb panel RPC, cancellation, crash teardown and host calculate() end to end", async () => {
  const saved = {
    parent: (globalThis as Record<string, unknown>).parent,
    location: (globalThis as Record<string, unknown>).location,
    origin: (globalThis as Record<string, unknown>).origin,
    document: (globalThis as Record<string, unknown>).document,
    addEventListener: (globalThis as Record<string, unknown>).addEventListener,
    removeEventListener: (globalThis as Record<string, unknown>).removeEventListener,
  };
  try {
    const hostOrigin = "https://app.test";
    const frameOrigin = "https://frames.test";
    const hostListeners = new Set<Listener>();
    const frameListeners = new Set<Listener>();
    const frameWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin === frameOrigin) {
          frameListeners.forEach((l) => l({ source: hostWindow, origin: hostOrigin, data }));
        }
      },
    };
    const hostWindow = {
      postMessage(data: unknown, targetOrigin: string) {
        if (targetOrigin === hostOrigin) {
          hostListeners.forEach((l) => l({ source: frameWindow, origin: frameOrigin, data }));
        }
      },
    };
    const createdFrame = {
      src: "",
      srcdoc: "",
      allow: "",
      title: "",
      style: { cssText: "" },
      remove() {},
      contentWindow: frameWindow,
    };
    Object.assign(globalThis, {
      location: { href: `${hostOrigin}/page.html` },
      document: { createElement: () => createdFrame },
      addEventListener: (_: string, l: Listener) => hostListeners.add(l),
      removeEventListener: (_: string, l: Listener) => hostListeners.delete(l),
    });

    const hostSignals: AbortSignal[] = [];
    const calcSignals: AbortSignal[] = [];
    const calcCalls: unknown[][] = [];
    const { embed } = await import("../src/embed.js");
    const editor = embed({ append() {} } as unknown as HTMLElement, {
      frameUrl: `${frameOrigin}/frame.html`,
      xtb: {
        runJob(request: Uint8Array, { signal }: { signal: AbortSignal }) {
          hostSignals.push(signal);
          if (request[0] === 2) return new Promise<Uint8Array>(() => {});
          if (request[0] === 3) return Promise.resolve("not-bytes" as unknown as Uint8Array);
          return Promise.resolve(new Uint8Array([...request, 42]));
        },
        calculate(input: { rsk: string }, opts?: Record<string, unknown>) {
          const { signal, ...rest } = opts ?? {};
          calcSignals.push(signal as AbortSignal);
          calcCalls.push([input, rest]);
          if (rest.maxSteps === 99) return new Promise<never>(() => {});
          return Promise.resolve({
            energy: -7.5,
            positions: [[0, 0, 0]],
            numbers: [6],
            gradient: [[0, 0, 0]],
            converged: true,
            steps: 4,
          });
        },
      },
    });

    const folder = await mkdtemp(join(tmpdir(), "reshiki-frame-"));
    await writeFile(join(folder, "editor.js"), defaultEditorStub(false));
    await writeFile(join(folder, "frame.js"), script);
    Object.assign(globalThis, {
      parent: hostWindow,
      location: new URL(createdFrame.src),
      document: { referrer: `${hostOrigin}/page.html`, getElementById: () => ({}) },
      addEventListener: (_: string, l: Listener) => frameListeners.add(l),
    });
    await import(pathToFileURL(join(folder, "frame.js")).href);

    await editor.ready;
    const mounted = (globalThis as { mounted?: MountedOptions }).mounted!;
    expect(
      await mounted.xtb!.runJob(new Uint8Array([1, 5]), { signal: new AbortController().signal }),
    ).toEqual(new Uint8Array([1, 5, 42]));
    await expect(
      mounted.xtb!.runJob(new Uint8Array([3]), { signal: new AbortController().signal }),
    ).rejects.toThrow("xtb.runJob must return a Uint8Array");

    const frameAbort = new AbortController();
    const pending = mounted.xtb!.runJob(new Uint8Array([2]), { signal: frameAbort.signal });
    frameAbort.abort(new Error("panel canceled"));
    await expect(pending).rejects.toThrow("panel canceled");
    expect(hostSignals.at(-1)?.aborted).toBe(true);

    expect(
      (await editor.calculate({ document: "tab-1", method: "gfn2", optimize: true })).energy,
    ).toBe(-7.5);
    expect(calcCalls).toEqual([[{ rsk: "saved rsk:tab-1" }, { method: "gfn2", optimize: true }]]);

    const crashPending = mounted
      .xtb!.runJob(new Uint8Array([2]), { signal: new AbortController().signal })
      .catch((e) => e);
    const crashCalc = editor.calculate({ optimize: true, maxSteps: 99 }).catch((e) => e);
    await new Promise((resolve) => setTimeout(resolve, 0));
    mounted.onCrash?.(new Error("xtb boom"));
    expect((await crashPending).message).toContain("xtb boom");
    expect((await crashCalc).message).toContain("xtb boom");
    expect(hostSignals.at(-1)?.aborted).toBe(true);
    expect(calcSignals.at(-1)?.aborted).toBe(true);
    editor.destroy();
    expect(hostListeners.size).toBe(0);
  } finally {
    Object.assign(globalThis, saved);
  }
});
