// demo-sw.js run against stand-ins for a service worker's scope: its caches,
// the network and the events the browser sends.
import { expect, test } from "bun:test";

const source = await Bun.file(new URL("./demo-sw.js", import.meta.url)).text();
const ORIGIN = "https://reshiki.com";
const WASM = "./dist/editor/reshiki_bg.0123456789ab.wasm";
const WORKER_WASM = "./dist/worker/reshiki_web_worker_bg.0123456789ab.wasm";
const EXAMPLES = "./src/demo-examples.123456abcdef.js";
// Releases can load the same modules, so only the marker tells their pages apart.
const pageOf = (build: string) =>
  `<html data-demo-build="${build}"><link href="${WASM}"><script>import("${EXAMPLES}")</script>`;
const ASSETS = [
  "./index.html",
  "./demo.webmanifest",
  "./icon-192.png",
  "./icon-512.png",
  WASM,
  WORKER_WASM,
  "./dist/worker/reshiki_web_worker.707191930161.js",
  "./src/worker.abcdef012345.js",
  "./src/worker-handler.0123456789ab.js",
  "./src/editor.abcdef012345.js",
  EXAMPLES,
];
// The files kept only once the visitor asks for every tool.
const TOOLS = ASSETS.filter((asset) => /worker/.test(asset));
const DRAWING = ASSETS.filter((asset) => !TOOLS.includes(asset));
const urls = (assets: string[]) => assets.map((asset) => `${ORIGIN}/demo/${asset.slice(2)}`).sort();

type Files = Record<string, string | number | Response>;
const files = (build: string, page = pageOf(build)): Files =>
  Object.fromEntries(
    ASSETS.map((asset) => [
      `${ORIGIN}/demo/${asset.slice(2)}`,
      asset === "./index.html" ? page : build,
    ]),
  );

// One origin's caches, shared by every worker version, as in a browser.
function origin() {
  const stores = new Map<string, Map<string, Response>>();
  const caches = {
    stores,
    keys: async () => [...stores.keys()],
    delete: async (name: string) => stores.delete(name),
    open: async (name: string) => {
      if (!stores.has(name)) stores.set(name, new Map());
      const store = stores.get(name)!;
      return {
        keys: async () => [...store.keys()].map((url) => ({ url })),
        put: async (url: string, response: Response) => {
          store.set(url, response);
        },
        match: async (url: string) => store.get(url)?.clone(),
        delete: async (url: string) => store.delete(url),
      };
    },
  };
  let network: Files | null = {};
  const fetch = async (input: string | Request) => {
    const url = typeof input === "string" ? input : input.url;
    if (!network) throw new TypeError("Failed to fetch");
    const body = network[url];
    if (typeof body === "number") return new Response("", { status: body });
    if (body instanceof Response) return body.clone();
    return body === undefined ? new Response("", { status: 404 }) : new Response(body);
  };
  return {
    caches,
    fetch,
    serve: (next: Files | null) => {
      network = next;
    },
  };
}

function worker(world: ReturnType<typeof origin>, build: string) {
  const listeners: Record<string, (event: unknown) => void> = {};
  let claimed = false;
  const self = {
    location: new URL(`${ORIGIN}/demo/demo-sw.js`),
    caches: world.caches,
    fetch: world.fetch,
    clients: { claim: async () => void (claimed = true) },
    addEventListener: (type: string, listener: (event: unknown) => void) => {
      listeners[type] = listener;
    },
  };
  new Function(
    "self",
    `const BUILD = ${JSON.stringify(build)}; const ASSETS = ${JSON.stringify(ASSETS)};\n${source}`,
  )(self);
  const lifecycle = async (type: string, fields = {}) => {
    let done!: Promise<unknown>;
    listeners[type]({ ...fields, waitUntil: (promise: Promise<unknown>) => (done = promise) });
    await done;
  };
  const ask = async (data: string) => {
    let held: unknown;
    await lifecycle("message", {
      data,
      ports: [{ postMessage: (saved: unknown) => (held = saved) }],
    });
    return held;
  };
  return {
    install: () => lifecycle("install"),
    activate: () => lifecycle("activate"),
    claimed: () => claimed,
    ensureOffline: () => ask("ensure-offline"),
    saveAll: () => ask("save-all"),
    // The response the worker gives, or null when the browser goes to the network.
    fetch: async (url: string, init: { method?: string; mode?: string } = {}) => {
      let answer: Promise<Response> | null = null;
      const request = { url, method: init.method ?? "GET", mode: init.mode ?? "cors" };
      listeners.fetch({
        request,
        respondWith: (response: Promise<Response>) => (answer = response),
      });
      return answer;
    },
  };
}

// With every tool saved, as releases from before the choice did for everyone.
async function installed(build: string, { tools = true } = {}) {
  const world = origin();
  world.serve(files(build));
  const sw = worker(world, build);
  await sw.install();
  await sw.activate();
  if (tools) expect(await sw.saveAll()).toBe("ready");
  const saved = (name = build) =>
    [...(world.caches.stores.get(`reshiki-demo:${name}`)?.keys() ?? [])].sort();
  return { world, sw, saved };
}

test("a first visit saves the editor and loads the tools only on use", async () => {
  const { world, sw, saved } = await installed("v1", { tools: false });
  expect(saved()).toEqual(urls(DRAWING));
  expect(await sw.ensureOffline()).toBe("drawing");
  const tool = new URL(WORKER_WASM, `${ORIGIN}/demo/`).href;
  expect(await (await sw.fetch(tool))!.text()).toBe("v1");
  expect(saved()).toEqual(urls(DRAWING));

  world.serve(null);
  const page = await sw.fetch(`${ORIGIN}/demo/`, { mode: "navigate" });
  expect(await page!.text()).toBe(pageOf("v1"));
  await expect(sw.fetch(tool)).rejects.toThrow();
});

test("a failed tools download keeps the editor and can be retried", async () => {
  const { world, sw, saved } = await installed("v1", { tools: false });
  world.serve({ ...files("v1"), [new URL(WORKER_WASM, `${ORIGIN}/demo/`).href]: 503 });
  expect(await sw.saveAll()).toBe("tools-failed");
  expect(saved()).toEqual(urls(DRAWING));

  // Storage can also run out partway through writing the tools.
  world.serve(files("v1"));
  const open = world.caches.open;
  world.caches.open = async (name) => {
    const cache = await open(name);
    return {
      ...cache,
      put: async (url, response) => {
        if (url.endsWith(".wasm")) throw new Error("quota exceeded");
        await cache.put(url, response);
      },
    };
  };
  expect(await sw.saveAll()).toBe("tools-failed");
  expect(saved()).toEqual(urls(DRAWING));

  world.caches.open = open;
  expect(await sw.saveAll()).toBe("ready");
  expect(saved()).toEqual(urls(ASSETS));
});

test("two tabs share a tools save, including a quota failure and retry", async () => {
  const { world, sw, saved } = await installed("v1", { tools: false });
  const tool = new URL(WORKER_WASM, `${ORIGIN}/demo/`).href;
  const open = world.caches.open;
  let writes = 0;
  world.caches.open = async (name) => {
    const cache = await open(name);
    return {
      ...cache,
      put: async (url, response) => {
        if (url === tool && ++writes === 1) throw new Error("quota exceeded");
        await cache.put(url, response);
      },
    };
  };

  // A failed tab must never roll back a save another tab reported as ready.
  expect(await Promise.all([sw.saveAll(), sw.saveAll()])).toEqual(["tools-failed", "tools-failed"]);
  expect(writes).toBe(1);
  expect(saved()).toEqual(urls(DRAWING));
  expect(await Promise.all([sw.saveAll(), sw.saveAll()])).toEqual(["ready", "ready"]);
  expect(writes).toBe(2);
  expect(saved()).toEqual(urls(ASSETS));
  world.serve(null);
  expect(await (await sw.fetch(tool))!.text()).toBe("v1");
});

test("an update keeps the tools only for visitors who already have them", async () => {
  for (const tools of [false, true]) {
    const { world, saved } = await installed("v1", { tools });
    world.serve(files("v2"));
    const v2 = worker(world, "v2");
    await v2.install();
    await v2.activate();
    expect(saved("v2")).toEqual(urls(tools ? ASSETS : DRAWING));
    expect(await v2.ensureOffline()).toBe(tools ? "ready" : "drawing");
  }
});

test("a repeat visit opens offline from the cache", async () => {
  const { world, sw } = await installed("v1");
  expect(sw.claimed()).toBe(true);
  world.serve(null);
  for (const url of [
    `${ORIGIN}/demo/`,
    `${ORIGIN}/demo/index.html`,
    `${ORIGIN}/demo/?from=app`,
    `${ORIGIN}/demo/open.html?example=aspirin`,
  ]) {
    const page = await sw.fetch(url, { mode: "navigate" });
    expect(await page!.text()).toBe(pageOf("v1"));
  }
  // A visitor can go offline before the first edit starts a chemistry worker.
  for (const file of ASSETS.slice(1)) {
    expect(await (await sw.fetch(`${ORIGIN}/demo/${file.slice(2)}`))!.text()).toBe("v1");
  }
});

test("a second tab uses the active release until the update takes over", async () => {
  const { world, sw: v1 } = await installed("v1");
  const url = `${ORIGIN}/demo/`;
  const next = pageOf("v2");
  world.serve({ ...files("v2"), [url]: next });
  const v2 = worker(world, "v2");
  await v2.install();
  expect(await (await v1.fetch(url, { mode: "navigate" }))!.text()).toBe(pageOf("v1"));
  world.serve(null);
  expect(await (await v1.fetch(new URL(WORKER_WASM, url).href))!.text()).toBe("v1");
  await v2.activate();
  expect(await (await v2.fetch(url, { mode: "navigate" }))!.text()).toBe(next);
  expect(await (await v2.fetch(new URL(WORKER_WASM, url).href))!.text()).toBe("v2");
});

test("the demo can still open online after eviction or loss of cache access", async () => {
  const { world, sw } = await installed("v1");
  await world.caches.delete("reshiki-demo:v1");
  const url = `${ORIGIN}/demo/`;
  const wasm = new URL(WASM, url).href;
  world.serve({ [url]: "new page", [wasm]: "module" });
  expect(await (await sw.fetch(url, { mode: "navigate" }))!.text()).toBe("new page");
  world.caches.open = async () => {
    throw new Error("storage unavailable");
  };
  expect(await (await sw.fetch(url, { mode: "navigate" }))!.text()).toBe("new page");
  expect(await (await sw.fetch(wasm))!.text()).toBe("module");
});

test("a registered worker repairs its own missing files before reporting ready offline", async () => {
  const { world, sw } = await installed("v1");
  const key = "reshiki-demo:v1";
  const icon = `${ORIGIN}/demo/icon-192.png`;
  world.caches.stores.get(key)!.delete(icon);
  world.serve(null);
  expect(await sw.ensureOffline()).toBe(false);
  expect(world.caches.stores.get(key)?.size).toBe(ASSETS.length - 1);
  // Repair only the missing icon. Even a completely offline visit can then succeed.
  world.serve({ [icon]: "icon" });
  expect(await sw.ensureOffline()).toBe("ready");
  world.serve(null);
  expect(await sw.ensureOffline()).toBe("ready");

  await world.caches.delete(key);
  world.serve(files("v2"));
  expect(await sw.ensureOffline()).toBe(false);
  expect(world.caches.stores.get(key)!.has(`${ORIGIN}/demo/index.html`)).toBe(false);
  world.serve(files("v1"));
  // The lost cache also held the choice to keep the tools.
  expect(await sw.ensureOffline()).toBe("drawing");
  expect(await sw.saveAll()).toBe("ready");
  // Losing one tool does not lose that choice.
  world.caches.stores.get(key)!.delete(new URL(WORKER_WASM, `${ORIGIN}/demo/`).href);
  expect(await sw.ensureOffline()).toBe("ready");
  expect(world.caches.stores.get(key)?.size).toBe(ASSETS.length);
  world.serve(null);
  const page = await sw.fetch(`${ORIGIN}/demo/`, { mode: "navigate" });
  expect(await page!.text()).toBe(pageOf("v1"));
});

test("a redirected cached page is copied so a navigation may use it", async () => {
  const { world, sw } = await installed("v1");
  const store = world.caches.stores.get("reshiki-demo:v1")!;
  const redirected = new Response(pageOf("v1"), {
    headers: {
      "Content-Security-Policy": "default-src 'self'",
      "Content-Encoding": "gzip",
      "Content-Length": "42",
    },
  });
  // Cache.match returns a fresh response with the original redirect history.
  redirected.clone = () =>
    Object.defineProperty(Response.prototype.clone.call(redirected), "redirected", { value: true });
  store.set(`${ORIGIN}/demo/index.html`, redirected);
  world.serve(null);
  const page = await sw.fetch(`${ORIGIN}/demo/`, { mode: "navigate" });
  expect(page!.redirected).toBe(false);
  expect(page!.headers.get("Content-Security-Policy")).toBe("default-src 'self'");
  expect(page!.headers.has("Content-Encoding")).toBe(false);
  expect(page!.headers.has("Content-Length")).toBe(false);
  expect(await page!.text()).toBe(pageOf("v1"));
});

test("requests that are not the demo's own files are left to the network", async () => {
  const { sw } = await installed("v1");
  const ignored: [string, { method?: string; mode?: string }][] = [
    [`${ORIGIN}/demo/index.html`, { method: "POST" }],
    [`${ORIGIN}/demo/${WASM.slice(2)}?download=1`, {}],
    [`${ORIGIN}/demo/drawing.cdxml`, {}],
    [`${ORIGIN}/demo/licenses/LICENSE`, { mode: "navigate" }],
    [`${ORIGIN}/guide/install/`, { mode: "navigate" }],
    [`${ORIGIN}/favicon.svg`, {}],
    ["https://cdn.jsdelivr.net/gh/notofonts/noto-cjk/font.otf", {}],
    ["https://example.com/demo/index.html", { mode: "navigate" }],
  ];
  for (const [url, init] of ignored) expect(await sw.fetch(url, init)).toBeNull();
});

test("a failed update keeps the old release and leaves no partial cache", async () => {
  const { world } = await installed("v1");
  world.serve({ ...files("v2"), [`${ORIGIN}/demo/icon-512.png`]: 503 });
  await expect(worker(world, "v2").install()).rejects.toThrow("HTTP 503");
  expect([...world.caches.stores.keys()]).toEqual(["reshiki-demo:v1"]);

  world.serve(null);
  await expect(worker(world, "v3").install()).rejects.toThrow();
  expect([...world.caches.stores.keys()]).toEqual(["reshiki-demo:v1"]);
});

test("an install that sees the previous release's page waits for the next check", async () => {
  const { world } = await installed("v1");
  // Every module is already the new release's. Only the page is stale.
  world.serve(files("v2", pageOf("v1")));
  await expect(worker(world, "v2").install()).rejects.toThrow("index.html");
  expect([...world.caches.stores.keys()]).toEqual(["reshiki-demo:v1"]);
});

test("the old release's cache stays until the new one activates, then only demo caches go", async () => {
  const { world, sw: v1 } = await installed("v1");
  await world.caches.open("someone-else");
  world.serve(files("v2"));
  const v2 = worker(world, "v2");
  await v2.install();
  // The old tab still loads its files from its own cache while v2 waits.
  world.serve(null);
  expect(await (await v1.fetch(`${ORIGIN}/demo/${WASM.slice(2)}`))!.text()).toBe("v1");
  expect([...world.caches.stores.keys()].sort()).toEqual([
    "reshiki-demo:v1",
    "reshiki-demo:v2",
    "someone-else",
  ]);

  await v2.activate();
  expect([...world.caches.stores.keys()].sort()).toEqual(["reshiki-demo:v2", "someone-else"]);
  expect(await (await v2.fetch(`${ORIGIN}/demo/${WASM.slice(2)}`))!.text()).toBe("v2");
});

test("install refuses HTML fallbacks even when a host returns HTTP 200", async () => {
  const { world } = await installed("v1");
  const html = new Response("<h1>Unavailable</h1>", { headers: { "Content-Type": "text/html" } });
  for (const file of ["./index.html", WASM, WORKER_WASM, "./src/editor.abcdef012345.js"]) {
    world.serve({ ...files("v2"), [`${ORIGIN}/demo/${file.slice(2)}`]: html });
    await expect(worker(world, "v2").install()).rejects.toThrow();
    expect([...world.caches.stores.keys()]).toEqual(["reshiki-demo:v1"]);
  }
});

test("install revalidates mutable assets and reuses cached content-hashed modules", async () => {
  const world = origin();
  world.serve(files("v1"));
  const seen = new Map<string, unknown>();
  const fetch = world.fetch;
  world.fetch = async (input: string | Request, init?: unknown) => {
    seen.set(String(input), init);
    return fetch(input);
  };
  const sw = worker(world, "v1");
  await sw.install();
  expect([...seen.keys()].sort()).toEqual(urls(DRAWING));
  await sw.saveAll();
  expect([...seen.keys()].sort()).toEqual(urls(ASSETS));
  for (const [url, init] of seen) {
    expect(init).toEqual({ cache: /\.(?:js|wasm)$/.test(url) ? "force-cache" : "no-cache" });
  }
});
