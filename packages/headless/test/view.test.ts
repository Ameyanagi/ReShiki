// Behavioral tests for <reshiki-view> with scoped DOM, fetch and renderSvg
// stand-ins, independent of a built Wasm bundle and without polluting other
// test files when run together under `bun test`.
import { afterAll, afterEach, beforeEach, describe, expect, mock, test } from "bun:test";
import { existsSync } from "node:fs";

type RenderSvgFn = (
  data: string | Uint8Array,
  format: string,
  options?: { svgText?: "outline" | "live"; theme?: "light" | "dark"; idPrefix?: string },
) => Promise<string>;

let activeRenderSvg: RenderSvgFn | undefined;
const hasWasm = existsSync(new URL("../dist/wasm/reshiki_web.js", import.meta.url));
const realIndex = hasWasm ? { ...(await import("../src/index.js")) } : undefined;

mock.module("../src/index.js", () => ({
  ...realIndex,
  renderSvg: (...args: Parameters<RenderSvgFn>) => {
    if (activeRenderSvg) return activeRenderSvg(...args);
    if (realIndex) return realIndex.renderSvg(...args);
    return Promise.reject(new Error("renderSvg mock is not configured"));
  },
}));

class FakeClassList {
  #set = new Set<string>();
  add(...names: string[]) {
    for (const name of names) this.#set.add(name);
  }
  remove(...names: string[]) {
    for (const name of names) this.#set.delete(name);
  }
  toggle(name: string, force?: boolean) {
    if (force === undefined) {
      if (this.#set.has(name)) {
        this.#set.delete(name);
        return false;
      }
      this.#set.add(name);
      return true;
    }
    if (force) this.#set.add(name);
    else this.#set.delete(name);
    return force;
  }
  contains(name: string) {
    return this.#set.has(name);
  }
}

class FakeNode extends EventTarget {
  classList = new FakeClassList();
  style: Record<string, string> = {};
  textContent = "";
  hidden = false;
  clientWidth = 400;
  clientHeight = 200;
  #attrs = new Map<string, string>();
  decodeCalls = 0;
  decodeHandler?: () => Promise<void>;

  get src() {
    return this.#attrs.get("src") ?? "";
  }
  set src(value: string) {
    this.#attrs.set("src", value);
  }
  getAttribute(name: string) {
    return this.#attrs.get(name) ?? null;
  }
  setAttribute(name: string, value: string) {
    this.#attrs.set(name, String(value));
  }
  hasAttribute(name: string) {
    return this.#attrs.has(name);
  }
  removeAttribute(name: string) {
    this.#attrs.delete(name);
  }
  getBoundingClientRect() {
    return {
      left: 0,
      top: 0,
      width: this.clientWidth,
      height: this.clientHeight,
      right: this.clientWidth,
      bottom: this.clientHeight,
    };
  }
  setPointerCapture(_pointerId: number) {}
  decode() {
    this.decodeCalls += 1;
    return this.decodeHandler ? this.decodeHandler() : Promise.resolve();
  }
}

class FakeShadowRoot {
  #markup = "";
  readonly nodes: Record<string, FakeNode> = {
    ".frame": new FakeNode(),
    ".stage": new FakeNode(),
    ".picture": new FakeNode(),
    ".status": new FakeNode(),
    ".bar": new FakeNode(),
    "[part~=zoom-out]": new FakeNode(),
    "[part~=zoom-in]": new FakeNode(),
    "[part~=fit]": new FakeNode(),
  };

  constructor() {
    this.nodes[".picture"].hidden = true;
    this.nodes[".bar"].hidden = true;
  }

  get innerHTML() {
    return this.#markup;
  }
  set innerHTML(value: string) {
    this.#markup = value;
  }
  querySelector(selector: string) {
    return this.nodes[selector] ?? null;
  }
}

class FakeHTMLElement extends EventTarget {
  isConnected = false;
  shadowRoot: FakeShadowRoot | null = null;
  #attrs = new Map<string, string>();

  attachShadow(_init: ShadowRootInit) {
    this.shadowRoot = new FakeShadowRoot();
    return this.shadowRoot;
  }
  getAttribute(name: string) {
    return this.#attrs.get(name) ?? null;
  }
  hasAttribute(name: string) {
    return this.#attrs.has(name);
  }
  setAttribute(name: string, value: string) {
    const before = this.#attrs.get(name) ?? null;
    const next = String(value);
    this.#attrs.set(name, next);
    const observed: string[] =
      (this.constructor as { observedAttributes?: string[] }).observedAttributes ?? [];
    if (observed.includes(name)) {
      (
        this as unknown as {
          attributeChangedCallback?: (n: string, o: string | null, v: string | null) => void;
        }
      ).attributeChangedCallback?.(name, before, next);
    }
  }
  removeAttribute(name: string) {
    if (!this.#attrs.has(name)) return;
    const before = this.#attrs.get(name) ?? null;
    this.#attrs.delete(name);
    const observed: string[] =
      (this.constructor as { observedAttributes?: string[] }).observedAttributes ?? [];
    if (observed.includes(name)) {
      (
        this as unknown as {
          attributeChangedCallback?: (n: string, o: string | null, v: string | null) => void;
        }
      ).attributeChangedCallback?.(name, before, null);
    }
  }
}

class FakeResizeObserver {
  static instances: FakeResizeObserver[] = [];
  observed = new Set<FakeNode>();
  disconnectCount = 0;
  #callback: () => void;

  constructor(callback: () => void) {
    this.#callback = callback;
    FakeResizeObserver.instances.push(this);
  }
  observe(target: FakeNode) {
    this.observed.add(target);
  }
  disconnect() {
    this.observed.clear();
    this.disconnectCount += 1;
  }
  trigger() {
    this.#callback();
  }
}

const registry = new Map<string, CustomElementConstructor>();
const savedGlobals = {
  HTMLElement: globalThis.HTMLElement,
  customElements: globalThis.customElements,
  document: globalThis.document,
  ResizeObserver: globalThis.ResizeObserver,
  fetch: globalThis.fetch,
  createObjectURL: URL.createObjectURL,
  revokeObjectURL: URL.revokeObjectURL,
};

let blobCounter = 0;
const activeBlobs = new Map<string, Blob>();
const revokedUrls: string[] = [];

Object.assign(globalThis, {
  HTMLElement: FakeHTMLElement,
  customElements: {
    get: (name: string) => registry.get(name),
    define: (name: string, ctor: CustomElementConstructor) => {
      registry.set(name, ctor);
    },
  },
  document: { baseURI: "https://example.test/pages/demo.html" },
  ResizeObserver: FakeResizeObserver,
});

URL.createObjectURL = ((blob: Blob) => {
  const url = `blob:reshiki-test/${++blobCounter}`;
  activeBlobs.set(url, blob);
  return url;
}) as typeof URL.createObjectURL;

URL.revokeObjectURL = ((url: string) => {
  revokedUrls.push(url);
  activeBlobs.delete(url);
}) as typeof URL.revokeObjectURL;

const { ReshikiView } = await import("../src/view.js");
type ReshikiViewInstance = InstanceType<typeof ReshikiView> & FakeHTMLElement;

const decoder = new TextDecoder();
const flushMicrotasks = async () => {
  await Promise.resolve();
  await Promise.resolve();
};

function createView(): {
  view: ReshikiViewInstance;
  frame: FakeNode;
  stage: FakeNode;
  picture: FakeNode;
  status: FakeNode;
  bar: FakeNode;
  zoomInBtn: FakeNode;
  zoomOutBtn: FakeNode;
  fitBtn: FakeNode;
  observer: FakeResizeObserver;
} {
  const before = FakeResizeObserver.instances.length;
  const view = new ReshikiView() as unknown as ReshikiViewInstance;
  const root = view.shadowRoot!;
  return {
    view,
    frame: root.nodes[".frame"],
    stage: root.nodes[".stage"],
    picture: root.nodes[".picture"],
    status: root.nodes[".status"],
    bar: root.nodes[".bar"],
    zoomInBtn: root.nodes["[part~=zoom-in]"],
    zoomOutBtn: root.nodes["[part~=zoom-out]"],
    fitBtn: root.nodes["[part~=fit]"],
    observer: FakeResizeObserver.instances[before],
  };
}

function connect(view: ReshikiViewInstance) {
  view.isConnected = true;
  (view as unknown as { connectedCallback(): void }).connectedCallback();
}

function disconnect(view: ReshikiViewInstance) {
  view.isConnected = false;
  (view as unknown as { disconnectedCallback(): void }).disconnectedCallback();
}

function waitEvent<T extends Event = Event>(target: EventTarget, type: string): Promise<T> {
  return new Promise((resolve) => {
    target.addEventListener(type, (event) => resolve(event as T), { once: true });
  });
}

function makeKeyEvent(
  key: string,
  modifiers: { altKey?: boolean; ctrlKey?: boolean; metaKey?: boolean } = {},
) {
  const event = new Event("keydown", { cancelable: true }) as Event & {
    key: string;
    altKey: boolean;
    ctrlKey: boolean;
    metaKey: boolean;
  };
  event.key = key;
  event.altKey = modifiers.altKey ?? false;
  event.ctrlKey = modifiers.ctrlKey ?? false;
  event.metaKey = modifiers.metaKey ?? false;
  return event;
}

function makeWheelEvent(
  deltaY: number,
  options: { ctrlKey?: boolean; metaKey?: boolean; clientX?: number; clientY?: number } = {},
) {
  const event = new Event("wheel", { cancelable: true }) as Event & {
    deltaY: number;
    ctrlKey: boolean;
    metaKey: boolean;
    clientX: number;
    clientY: number;
  };
  event.deltaY = deltaY;
  event.ctrlKey = options.ctrlKey ?? false;
  event.metaKey = options.metaKey ?? false;
  event.clientX = options.clientX ?? 200;
  event.clientY = options.clientY ?? 100;
  return event;
}

function pointer(
  target: EventTarget,
  type: string,
  x = 0,
  y = 0,
  extra: { pointerId?: number; pointerType?: string; button?: number } = {},
) {
  const init = { pointerId: 1, pointerType: "mouse", button: 0, ...extra, clientX: x, clientY: y };
  target.dispatchEvent(Object.assign(new Event(type, { cancelable: true }), init));
}

function parseTransform(transform: string): [number, number] {
  const match = transform.match(/translate\(([-\d.]+)px,\s*([-\d.]+)px\)/);
  if (!match) throw new Error(`Unexpected transform: ${transform}`);
  return [Number(match[1]), Number(match[2])];
}

function deferred<T>() {
  let resolve!: (value: T | PromiseLike<T>) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("<reshiki-view>", () => {
  const renderCalls: {
    text: string;
    format: string;
    options: { svgText?: "outline" | "live"; theme?: "light" | "dark"; idPrefix?: string };
  }[] = [];

  beforeEach(() => {
    renderCalls.length = 0;
    revokedUrls.length = 0;
    activeBlobs.clear();
    globalThis.fetch = savedGlobals.fetch;
    activeRenderSvg = async (data, format, options = {}) => {
      const text = typeof data === "string" ? data : decoder.decode(data);
      renderCalls.push({ text, format, options });
      return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100" data-theme="${options.theme ?? "inherit"}">${text}</svg>`;
    };
  });

  afterEach(() => {
    activeRenderSvg = undefined;
    globalThis.fetch = savedGlobals.fetch;
  });

  afterAll(() => {
    activeRenderSvg = undefined;
    Object.assign(globalThis, {
      HTMLElement: savedGlobals.HTMLElement,
      customElements: savedGlobals.customElements,
      document: savedGlobals.document,
      ResizeObserver: savedGlobals.ResizeObserver,
      fetch: savedGlobals.fetch,
    });
    URL.createObjectURL = savedGlobals.createObjectURL;
    URL.revokeObjectURL = savedGlobals.revokeObjectURL;
  });

  test("registers ReshikiView as <reshiki-view> with accessible defaults and controls toggle", () => {
    expect(registry.get("reshiki-view")).toBe(ReshikiView as unknown as CustomElementConstructor);
    const { view, stage, bar, picture } = createView();

    expect(stage.getAttribute("aria-label")).toBe("Drawing");
    expect(bar.hidden).toBeTrue();
    expect(picture.hidden).toBeTrue();

    view.setAttribute("alt", "Caffeine structure");
    expect(stage.getAttribute("aria-label")).toBe("Caffeine structure");
    view.removeAttribute("alt");
    expect(stage.getAttribute("aria-label")).toBe("Drawing");

    view.setAttribute("controls", "");
    expect(bar.hidden).toBeFalse();
    view.removeAttribute("controls");
    expect(bar.hidden).toBeTrue();
  });

  test("loads from src with default rsk format, emits load, and renders as a blob-backed image", async () => {
    const requested: string[] = [];
    globalThis.fetch = (async (url: URL | RequestInfo) => {
      requested.push(String(url));
      return new Response('{"version":49}', { status: 200 });
    }) as unknown as typeof fetch;

    const { view, picture, status } = createView();
    view.setAttribute("src", "drawings/scheme.rsk");
    const loaded = waitEvent(view, "load");
    connect(view);
    await loaded;

    expect(requested).toEqual(["https://example.test/pages/drawings/scheme.rsk"]);
    expect(renderCalls).toEqual([{ text: '{"version":49}', format: "rsk", options: {} }]);
    expect(picture.hidden).toBeFalse();
    expect(picture.src.startsWith("blob:reshiki-test/")).toBeTrue();
    expect(status.textContent).toBe("");

    const blob = activeBlobs.get(picture.src);
    expect(blob).toBeDefined();
    expect(blob?.type).toBe("image/svg+xml");
    expect(await blob?.text()).toContain('viewBox="0 0 200 100"');
  });

  test("load(data, format?) uses format attribute fallback, accepts bytes, and aborts superseded loads", async () => {
    const first = deferred<string>();
    const second = deferred<string>();
    let callIndex = 0;
    activeRenderSvg = async (data, format, options = {}) => {
      const text = typeof data === "string" ? data : decoder.decode(data);
      renderCalls.push({ text, format, options });
      return callIndex++ === 0 ? first.promise : second.promise;
    };

    const { view, picture } = createView();
    connect(view);
    view.setAttribute("format", "smiles");

    const p1 = view.load("CCO");
    const p1Rejection = p1.catch((error) => error);
    const p2 = view.load(new TextEncoder().encode("c1ccccc1"), "mol");
    const loadEvents: Event[] = [];
    view.addEventListener("load", (event) => loadEvents.push(event));

    second.resolve('<svg viewBox="0 0 100 100">benzene</svg>');
    first.resolve('<svg viewBox="0 0 100 100">ethanol</svg>');

    await expect(p2).resolves.toBeUndefined();
    expect(await p1Rejection).toMatchObject({ name: "AbortError" });
    expect(loadEvents).toHaveLength(1);
    expect(renderCalls).toEqual([
      { text: "CCO", format: "smiles", options: {} },
      { text: "c1ccccc1", format: "mol", options: {} },
    ]);
    expect(await activeBlobs.get(picture.src)?.text()).toContain("benzene");

    // Changing format without src leaves load() content untouched.
    const countBefore = renderCalls.length;
    view.setAttribute("format", "inchi");
    await flushMicrotasks();
    expect(renderCalls).toHaveLength(countBefore);
  });

  test("two independent views keep separate drawings, themes, transforms and events", async () => {
    const a = createView();
    const b = createView();
    a.view.setAttribute("alt", "Reaction A");
    b.view.setAttribute("alt", "Molecule B");
    b.view.setAttribute("theme", "dark");
    connect(a.view);
    connect(b.view);

    const aLoads: Event[] = [];
    const bLoads: Event[] = [];
    a.view.addEventListener("load", (e) => aLoads.push(e));
    b.view.addEventListener("load", (e) => bLoads.push(e));

    await Promise.all([
      a.view.load("DRAWING_A", "rsk"),
      b.view.load("CN1C=NC2=C1C(=O)N(C(=O)N2C)C", "smiles"),
    ]);

    expect(aLoads).toHaveLength(1);
    expect(bLoads).toHaveLength(1);
    expect(a.picture.src).not.toBe(b.picture.src);
    expect(a.frame.classList.contains("dark")).toBeFalse();
    expect(a.frame.classList.contains("light")).toBeFalse();
    expect(b.frame.classList.contains("dark")).toBeTrue();

    // Zooming and panning A must not move B.
    const bWidthBefore = b.picture.style.width;
    const bTransformBefore = b.picture.style.transform;
    a.view.zoomIn();
    a.stage.dispatchEvent(makeKeyEvent("ArrowLeft"));

    expect(a.picture.style.width).toBe("500px");
    expect(a.stage.classList.contains("zoomed")).toBeTrue();
    expect(b.picture.style.width).toBe(bWidthBefore);
    expect(b.picture.style.transform).toBe(bTransformBefore);
    expect(b.stage.classList.contains("zoomed")).toBeFalse();

    // Disconnecting A revokes only A's blob URL; B stays intact.
    const aUrl = a.picture.src;
    const bUrl = b.picture.src;
    disconnect(a.view);
    await flushMicrotasks();

    expect(revokedUrls).toContain(aUrl);
    expect(revokedUrls).not.toContain(bUrl);
    expect(b.picture.hidden).toBeFalse();
    expect(b.picture.src).toBe(bUrl);
  });

  test("changing src aborts superseded fetch, revokes prior blob, and removing src clears view", async () => {
    const signals: AbortSignal[] = [];
    const firstFetch = deferred<Response>();
    globalThis.fetch = ((url: URL | RequestInfo, init?: RequestInit) => {
      if (init?.signal) signals.push(init.signal);
      if (String(url).endsWith("first.rsk")) return firstFetch.promise;
      return Promise.resolve(new Response("SECOND_RSK", { status: 200 }));
    }) as unknown as typeof fetch;

    const { view, picture, status } = createView();
    connect(view);

    const loads: Event[] = [];
    view.addEventListener("load", (e) => loads.push(e));

    view.setAttribute("src", "first.rsk");
    view.setAttribute("src", "second.rsk");
    await waitEvent(view, "load");

    expect(signals).toHaveLength(2);
    expect(signals[0].aborted).toBeTrue();
    expect(signals[1].aborted).toBeFalse();
    expect(loads).toHaveLength(1);
    const secondUrl = picture.src;
    expect(await activeBlobs.get(secondUrl)?.text()).toContain("SECOND_RSK");

    // Resolve the aborted fetch late and confirm it does nothing.
    firstFetch.resolve(new Response("STALE_RSK", { status: 200 }));
    await flushMicrotasks();
    expect(picture.src).toBe(secondUrl);
    expect(loads).toHaveLength(1);

    // Changing src to a third file revokes the second URL and refits zoom.
    view.zoomIn();
    expect(picture.style.width).toBe("500px");
    view.setAttribute("src", "third.rsk");
    await waitEvent(view, "load");
    expect(revokedUrls).toContain(secondUrl);
    expect(picture.style.width).toBe("400px");

    // Removing src clears image, revokes URL, and clears status.
    const thirdUrl = picture.src;
    view.removeAttribute("src");
    await flushMicrotasks();
    expect(revokedUrls).toContain(thirdUrl);
    expect(picture.hidden).toBeTrue();
    expect(picture.src).toBe("");
    expect(status.textContent).toBe("");
  });

  test("disconnect tears down observer, fetch and blob URL, while synchronous move keeps them", async () => {
    const { view, picture, stage, observer } = createView();
    connect(view);
    await view.load("MOLECULE", "rsk");
    const firstUrl = picture.src;

    // A DOM move disconnects and reconnects before the microtask runs.
    disconnect(view);
    connect(view);
    await flushMicrotasks();
    expect(observer.disconnectCount).toBe(0);
    expect(revokedUrls).toEqual([]);
    expect(picture.src).toBe(firstUrl);

    // A real disconnect cleans up observer and revokes the blob URL.
    stage.classList.add("moving");
    disconnect(view);
    await flushMicrotasks();
    expect(observer.disconnectCount).toBe(1);
    expect(revokedUrls).toEqual([firstUrl]);
    expect(picture.hidden).toBeTrue();
    expect(stage.classList.contains("moving")).toBeFalse();

    // Reconnecting re-attaches the retained blob with a fresh URL.
    connect(view);
    expect(observer.observed.has(stage)).toBeTrue();
    expect(picture.hidden).toBeFalse();
    expect(picture.src).not.toBe(firstUrl);
    expect(activeBlobs.has(picture.src)).toBeTrue();

    // Disconnecting mid-fetch aborts the fetch and retries it on reconnect.
    let fetchCount = 0;
    const abortedSignals: AbortSignal[] = [];
    const pendingFetch = deferred<Response>();
    globalThis.fetch = ((_url: URL | RequestInfo, init?: RequestInit) => {
      fetchCount += 1;
      if (init?.signal) abortedSignals.push(init.signal);
      if (fetchCount === 1) return pendingFetch.promise;
      return Promise.resolve(new Response("RETRIED_RSK", { status: 200 }));
    }) as unknown as typeof fetch;

    view.setAttribute("src", "slow.rsk");
    disconnect(view);
    await flushMicrotasks();
    expect(abortedSignals[0].aborted).toBeTrue();

    const reloaded = waitEvent(view, "load");
    connect(view);
    await reloaded;
    expect(fetchCount).toBe(2);
    expect(await activeBlobs.get(picture.src)?.text()).toContain("RETRIED_RSK");
  });

  test("emits error event and updates status on HTTP, network and renderSvg failures", async () => {
    globalThis.fetch = (async () =>
      new Response("Not found", { status: 404 })) as unknown as typeof fetch;

    const { view, status } = createView();
    connect(view);

    const httpError = waitEvent<ErrorEvent>(view, "error");
    view.setAttribute("src", "missing.rsk");
    const httpEvent = await httpError;
    expect(httpEvent.message).toBe("Could not load missing.rsk: HTTP 404");
    expect(status.textContent).toBe("Could not load missing.rsk: HTTP 404");

    // Network fetch rejection emits error and updates status.
    globalThis.fetch = (async () => {
      throw new TypeError("Network offline");
    }) as unknown as typeof fetch;
    const netError = waitEvent<ErrorEvent>(view, "error");
    view.setAttribute("src", "offline.rsk");
    const netEvent = await netError;
    expect(netEvent.message).toBe("Network offline");
    expect(status.textContent).toBe("Network offline");

    // Render error via load() rejects AND emits error.
    activeRenderSvg = async () => {
      throw Object.assign(new Error("Invalid SMILES at byte 2"), { code: "failed" });
    };
    const renderError = waitEvent<ErrorEvent>(view, "error");
    await expect(view.load("C(", "smiles")).rejects.toThrow("Invalid SMILES at byte 2");
    const renderEvent = await renderError;
    expect(renderEvent.message).toBe("Invalid SMILES at byte 2");
    expect(status.textContent).toBe("Invalid SMILES at byte 2");

    // A failing superseded render stays silent.
    const slowFail = deferred<string>();
    const fastOk = deferred<string>();
    let n = 0;
    activeRenderSvg = () => (n++ === 0 ? slowFail.promise : fastOk.promise);
    const errors: ErrorEvent[] = [];
    view.addEventListener("error", (e) => errors.push(e as ErrorEvent));

    const pSlow = view.load("BAD", "rsk");
    const pSlowRejection = pSlow.catch((error) => error);
    const pFast = view.load("GOOD", "rsk");
    fastOk.resolve('<svg viewBox="0 0 100 100">ok</svg>');
    slowFail.reject(new Error("stale failure"));

    await expect(pFast).resolves.toBeUndefined();
    expect(await pSlowRejection).toMatchObject({ name: "AbortError" });
    expect(errors).toHaveLength(0);
  });

  test("theme handles light, dark, and omitted inheritance, and preserves camera on redraw", async () => {
    const { view, frame, picture } = createView();
    connect(view);

    // Omitted theme passes no theme option and sets neither light nor dark class.
    await view.load("DRAWING", "rsk");
    expect(renderCalls[0].options).toEqual({});
    expect(frame.classList.contains("light")).toBeFalse();
    expect(frame.classList.contains("dark")).toBeFalse();

    // Zoom and pan before switching theme; camera must be preserved on theme redraw.
    view.zoomIn();
    view.shadowRoot!.nodes[".stage"].dispatchEvent(makeKeyEvent("ArrowRight"));
    const widthBefore = picture.style.width;
    const transformBefore = picture.style.transform;

    const darkLoaded = waitEvent(view, "load");
    view.setAttribute("theme", "dark");
    await darkLoaded;
    expect(renderCalls[1].options).toEqual({ theme: "dark" });
    expect(frame.classList.contains("dark")).toBeTrue();
    expect(frame.classList.contains("light")).toBeFalse();
    expect(picture.style.width).toBe(widthBefore);
    expect(picture.style.transform).toBe(transformBefore);

    const lightLoaded = waitEvent(view, "load");
    view.setAttribute("theme", "light");
    await lightLoaded;
    expect(renderCalls[2].options).toEqual({ theme: "light" });
    expect(frame.classList.contains("light")).toBeTrue();
    expect(frame.classList.contains("dark")).toBeFalse();

    // Removing theme reverts to inherited (no theme option, no explicit class).
    const inheritedLoaded = waitEvent(view, "load");
    view.removeAttribute("theme");
    await inheritedLoaded;
    expect(renderCalls[3].options).toEqual({});
    expect(frame.classList.contains("light")).toBeFalse();
    expect(frame.classList.contains("dark")).toBeFalse();
  });

  test("zoomIn, zoomOut, fit, toolbar buttons, resize, wheel and keyboard controls", async () => {
    const { view, stage, picture, zoomInBtn, zoomOutBtn, fitBtn, observer } = createView();
    stage.clientWidth = 400;
    stage.clientHeight = 200;
    connect(view);
    await view.load("SCHEME", "rsk");

    // 200x100 SVG fitted into 400x200 stage -> 400x200 at translate(0px, 0px).
    expect(picture.style.width).toBe("400px");
    expect(picture.style.height).toBe("200px");
    expect(parseTransform(picture.style.transform)).toEqual([0, 0]);
    expect(stage.classList.contains("zoomed")).toBeFalse();

    // zoomIn / zoomOut / clamp bounds (0.5x to 8x) / fit.
    view.zoomIn();
    expect(picture.style.width).toBe("500px");
    expect(stage.classList.contains("zoomed")).toBeTrue();

    for (let i = 0; i < 20; i += 1) view.zoomIn();
    expect(picture.style.width).toBe("3200px"); // 400 * 8

    for (let i = 0; i < 30; i += 1) view.zoomOut();
    expect(picture.style.width).toBe("200px"); // 400 * 0.5
    expect(stage.classList.contains("zoomed")).toBeFalse();

    view.fit();
    expect(picture.style.width).toBe("400px");
    expect(parseTransform(picture.style.transform)).toEqual([0, 0]);

    // Built-in toolbar buttons delegate to zoomIn, zoomOut, fit.
    zoomInBtn.dispatchEvent(new Event("click"));
    expect(picture.style.width).toBe("500px");
    zoomOutBtn.dispatchEvent(new Event("click"));
    expect(picture.style.width).toBe("400px");
    zoomInBtn.dispatchEvent(new Event("click"));
    fitBtn.dispatchEvent(new Event("click"));
    expect(picture.style.width).toBe("400px");

    // Keyboard shortcuts: +, =, -, arrows, 0, Home; Tab/Escape/Ctrl ignored.
    const plus = makeKeyEvent("+");
    stage.dispatchEvent(plus);
    expect(plus.defaultPrevented).toBeTrue();
    expect(picture.style.width).toBe("500px");

    const equals = makeKeyEvent("=");
    stage.dispatchEvent(equals);
    expect(equals.defaultPrevented).toBeTrue();
    expect(picture.style.width).toBe("625px");

    const minus = makeKeyEvent("-");
    stage.dispatchEvent(minus);
    expect(minus.defaultPrevented).toBeTrue();
    expect(picture.style.width).toBe("500px");

    const [xBefore, yBefore] = parseTransform(picture.style.transform);
    const arrowLeft = makeKeyEvent("ArrowLeft");
    stage.dispatchEvent(arrowLeft);
    expect(arrowLeft.defaultPrevented).toBeTrue();
    expect(parseTransform(picture.style.transform)).toEqual([xBefore + 40, yBefore]);

    const arrowDown = makeKeyEvent("ArrowDown");
    stage.dispatchEvent(arrowDown);
    expect(arrowDown.defaultPrevented).toBeTrue();
    expect(parseTransform(picture.style.transform)).toEqual([xBefore + 40, yBefore - 40]);

    const zero = makeKeyEvent("0");
    stage.dispatchEvent(zero);
    expect(zero.defaultPrevented).toBeTrue();
    expect(picture.style.width).toBe("400px");
    expect(parseTransform(picture.style.transform)).toEqual([0, 0]);

    stage.dispatchEvent(makeKeyEvent("+"));
    const home = makeKeyEvent("Home");
    stage.dispatchEvent(home);
    expect(home.defaultPrevented).toBeTrue();
    expect(picture.style.width).toBe("400px");

    for (const ignored of [
      makeKeyEvent("Tab"),
      makeKeyEvent("Escape"),
      makeKeyEvent("+", { ctrlKey: true }),
      makeKeyEvent("-", { metaKey: true }),
      makeKeyEvent("ArrowLeft", { altKey: true }),
    ]) {
      stage.dispatchEvent(ignored);
      expect(ignored.defaultPrevented).toBeFalse();
    }
    expect(picture.style.width).toBe("400px");

    // Plain wheel scrolls page (not prevented); Ctrl+wheel zooms; dblclick fits.
    const plainWheel = makeWheelEvent(-120);
    stage.dispatchEvent(plainWheel);
    expect(plainWheel.defaultPrevented).toBeFalse();
    expect(picture.style.width).toBe("400px");

    const ctrlWheel = makeWheelEvent(-300, { ctrlKey: true });
    stage.dispatchEvent(ctrlWheel);
    expect(ctrlWheel.defaultPrevented).toBeTrue();
    expect(Number.parseFloat(picture.style.width)).toBeGreaterThan(400);

    stage.dispatchEvent(new Event("dblclick"));
    expect(picture.style.width).toBe("400px");

    // ResizeObserver refits image to the new stage dimensions.
    stage.clientWidth = 200;
    stage.clientHeight = 200;
    observer.trigger();
    expect(picture.style.width).toBe("200px");
    expect(picture.style.height).toBe("100px");
    expect(parseTransform(picture.style.transform)).toEqual([0, 50]);
  });

  test("failed src replacement clears prior drawing and later theme changes never restore it or fire load", async () => {
    const { view, picture, status } = createView();
    connect(view);

    await view.load("DRAWING_A", "rsk");
    const urlA = picture.src;
    expect(picture.hidden).toBeFalse();
    expect(await activeBlobs.get(urlA)?.text()).toContain("DRAWING_A");

    globalThis.fetch = (async () =>
      new Response("Not found", { status: 404 })) as unknown as typeof fetch;

    const loads: Event[] = [];
    view.addEventListener("load", (event) => loads.push(event));
    const errorEvent = waitEvent<ErrorEvent>(view, "error");

    view.setAttribute("src", "missing-b.rsk");
    const err = await errorEvent;
    expect(err.message).toBe("Could not load missing-b.rsk: HTTP 404");
    expect(status.textContent).toBe("Could not load missing-b.rsk: HTTP 404");
    expect(revokedUrls).toContain(urlA);
    expect(picture.hidden).toBeTrue();
    expect(picture.src).toBe("");
    expect(activeBlobs.size).toBe(0);

    const rendersAfterFailure = renderCalls.length;
    view.setAttribute("theme", "dark");
    await flushMicrotasks();
    view.setAttribute("theme", "light");
    await flushMicrotasks();
    view.removeAttribute("theme");
    await flushMicrotasks();

    expect(renderCalls).toHaveLength(rendersAfterFailure);
    expect(loads).toHaveLength(0);
    expect(picture.hidden).toBeTrue();
    expect(picture.src).toBe("");
    expect(activeBlobs.size).toBe(0);
  });

  test("slow src replacing a still-rendering load() rejects with AbortError instead of a promise cycle", async () => {
    const slowRender = deferred<string>();
    const slowFetch = deferred<Response>();
    let renders = 0;
    activeRenderSvg = async (data, format, options = {}) => {
      const text = typeof data === "string" ? data : decoder.decode(data);
      renderCalls.push({ text, format, options });
      if (renders++ === 0) return slowRender.promise;
      return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">${text}</svg>`;
    };
    globalThis.fetch = (() => slowFetch.promise) as unknown as typeof fetch;

    const { view, picture } = createView();
    connect(view);

    const loads: Event[] = [];
    const errors: ErrorEvent[] = [];
    view.addEventListener("load", (event) => loads.push(event));
    view.addEventListener("error", (event) => errors.push(event as ErrorEvent));

    const pendingLoad = view.load("FIRST_LOAD", "rsk");
    const pendingError = pendingLoad.catch((error) => error);

    // Replace the in-flight load() with a slow src download before renderSvg settles.
    view.setAttribute("src", "slow-replacement.rsk");
    slowRender.resolve('<svg viewBox="0 0 100 100">stale</svg>');

    const reason = await pendingError;
    expect(reason).toBeInstanceOf(DOMException);
    expect(reason).not.toBeInstanceOf(TypeError);
    expect((reason as DOMException).name).toBe("AbortError");
    expect(loads).toHaveLength(0);
    expect(errors).toHaveLength(0);

    const srcLoaded = waitEvent(view, "load");
    slowFetch.resolve(new Response("REPLACEMENT_RSK", { status: 200 }));
    await srcLoaded;

    expect(loads).toHaveLength(1);
    expect(errors).toHaveLength(0);
    expect(await activeBlobs.get(picture.src)?.text()).toContain("REPLACEMENT_RSK");
  });

  test("genuine img.decode failure clears picture, fires error once, emits no load, and rejects", async () => {
    const { view, picture, status } = createView();
    connect(view);

    // Show an initial drawing so we also confirm a decode failure clears it.
    await view.load("GOOD_DRAWING", "rsk");
    const goodUrl = picture.src;
    expect(picture.hidden).toBeFalse();

    const decodeError = new DOMException("The source image cannot be decoded.", "EncodingError");
    picture.decodeHandler = () => Promise.reject(decodeError);

    const loads: Event[] = [];
    const errors: ErrorEvent[] = [];
    view.addEventListener("load", (event) => loads.push(event));
    view.addEventListener("error", (event) => errors.push(event as ErrorEvent));

    await expect(view.load("CORRUPT_SVG", "rsk")).rejects.toThrow(
      "The source image cannot be decoded.",
    );

    expect(loads).toHaveLength(0);
    expect(errors).toHaveLength(1);
    expect(errors[0].error).toBe(decodeError);
    expect(errors[0].message).toBe("The source image cannot be decoded.");
    expect(status.textContent).toBe("The source image cannot be decoded.");
    expect(picture.hidden).toBeTrue();
    expect(picture.src).toBe("");
    expect(revokedUrls).toContain(goodUrl);
    expect(activeBlobs.size).toBe(0);

    // A src-driven decode failure also fires error once (not duplicated) and emits no load.
    globalThis.fetch = (async () =>
      new Response("CORRUPT_FROM_SRC", { status: 200 })) as unknown as typeof fetch;
    const srcError = waitEvent<ErrorEvent>(view, "error");
    view.setAttribute("src", "corrupt.rsk");
    await srcError;
    await flushMicrotasks();

    expect(loads).toHaveLength(0);
    expect(errors).toHaveLength(2);
    expect(picture.hidden).toBeTrue();
    expect(picture.src).toBe("");
    expect(activeBlobs.size).toBe(0);
  });

  test("explicit light/dark themes set stage paper backgrounds with --reshiki-view-background override", async () => {
    const { view, frame } = createView();
    connect(view);

    const styleMatch = view.shadowRoot!.innerHTML.match(/<style>([\s\S]*?)<\/style>/);
    expect(styleMatch).not.toBeNull();
    const css = styleMatch![1];

    expect(css).toContain(".frame.light{color-scheme:light;--v-paper:#fff}");
    expect(css).toContain(".frame.dark{color-scheme:dark;--v-paper:#0f1217}");
    expect(css).toContain("background:var(--reshiki-view-background,var(--v-paper,transparent))");

    // Omitted theme keeps frame unclassed (transparent fallback unless overridden).
    await view.load("PAPER_TEST", "rsk");
    expect(frame.classList.contains("light")).toBeFalse();
    expect(frame.classList.contains("dark")).toBeFalse();

    const lightLoaded = waitEvent(view, "load");
    view.setAttribute("theme", "light");
    await lightLoaded;
    expect(frame.classList.contains("light")).toBeTrue();
    expect(frame.classList.contains("dark")).toBeFalse();

    const darkLoaded = waitEvent(view, "load");
    view.setAttribute("theme", "dark");
    await darkLoaded;
    expect(frame.classList.contains("dark")).toBeTrue();
    expect(frame.classList.contains("light")).toBeFalse();
  });

  test("detached load() overrides prior src on append, while a subsequently set src wins", async () => {
    const requested: string[] = [];
    globalThis.fetch = (async (url: URL | RequestInfo) => {
      requested.push(String(url));
      return new Response(`FETCHED:${String(url).split("/").at(-1)}`, { status: 200 });
    }) as unknown as typeof fetch;

    const first = createView();
    let loads = 0;
    first.view.addEventListener("load", () => (loads += 1));
    first.view.setAttribute("src", "old.rsk");
    const p1 = first.view.load("NEWER_LOAD", "rsk");
    await flushMicrotasks();
    expect(first.picture.hidden).toBeTrue();
    connect(first.view);
    await expect(p1).resolves.toBeUndefined();
    expect(requested).toEqual([]);
    expect(loads).toBe(1);
    expect(await activeBlobs.get(first.picture.src)?.text()).toContain("NEWER_LOAD");

    const afterAppend = waitEvent(first.view, "load");
    first.view.setAttribute("src", "after.rsk");
    await afterAppend;
    expect(requested).toEqual(["https://example.test/pages/after.rsk"]);
    expect(await activeBlobs.get(first.picture.src)?.text()).toContain("FETCHED:after.rsk");

    requested.length = 0;
    loads = 0;
    const second = createView();
    second.view.addEventListener("load", () => (loads += 1));
    second.view.setAttribute("src", "old.rsk");
    const p2Err = second.view.load("MIDDLE_LOAD", "rsk").catch((e) => e);
    second.view.setAttribute("src", "newer.rsk");
    await flushMicrotasks();
    const newerLoaded = waitEvent(second.view, "load");
    connect(second.view);
    await newerLoaded;
    expect(await p2Err).toMatchObject({ name: "AbortError" });
    expect(requested).toEqual(["https://example.test/pages/newer.rsk"]);
    expect(loads).toBe(1);
    expect(await activeBlobs.get(second.picture.src)?.text()).toContain("FETCHED:newer.rsk");
  });

  test("pointer drag pans, two-finger gesture zooms and pans, and release/cancel ends the gesture", async () => {
    const { view, stage, picture } = createView();
    const state = () => [
      stage.classList.contains("moving"),
      ...parseTransform(picture.style.transform),
    ];
    connect(view);
    await view.load("POINTERS", "rsk");

    pointer(stage, "pointerdown", 100, 50, { button: 2 });
    pointer(stage, "pointermove", 140, 80);
    expect(state()).toEqual([false, 0, 0]);

    pointer(stage, "pointerdown", 100, 80);
    pointer(stage, "pointermove", 135, 60);
    expect(state()).toEqual([true, 35, -20]);
    pointer(stage, "pointerup", 135, 60);
    pointer(stage, "pointermove", 200, 100);
    expect(state()).toEqual([false, 35, -20]);

    view.fit();
    const touch = (type: string, id: number, x = 0, y = 0) =>
      pointer(stage, type, x, y, { pointerId: id, pointerType: "touch" });
    touch("pointerdown", 10, 180, 100);
    touch("pointerdown", 11, 220, 100);
    touch("pointermove", 11, 260, 100);
    expect([picture.style.width, stage.classList.contains("zoomed"), ...state()]).toEqual([
      "800px",
      true,
      true,
      -180,
      -100,
    ]);

    touch("pointerup", 11, 260, 100);
    touch("pointermove", 10, 195, 110);
    expect(state()).toEqual([true, -165, -90]);
    touch("pointercancel", 10);
    touch("pointermove", 10, 250, 150);
    expect(state()).toEqual([false, -165, -90]);

    pointer(stage, "pointerdown", 100, 100, { pointerId: 20 });
    pointer(stage, "pointermove", 110, 105, { pointerId: 20 });
    expect(state()).toEqual([true, -155, -85]);
    pointer(stage, "lostpointercapture", 0, 0, { pointerId: 20 });
    pointer(stage, "pointermove", 200, 200, { pointerId: 20 });
    expect(state()).toEqual([false, -155, -85]);
  });
});
