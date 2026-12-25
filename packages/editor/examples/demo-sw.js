// Offline support for the reshiki.com/demo/ page, registered by demo.html once
// packaged. scripts/package_web_demo.sh copies it beside index.html and puts
// two lines in front of it: `const BUILD = "<release>";` and
// `const ASSETS = [...]`, the page's files as URLs relative to this script.
//
// Each release keeps its files in its own cache, filled completely or not at
// all, so a failed update leaves the previous release working. Without
// skipWaiting a new release activates only once no tab uses the old one, so
// deleting the old cache then cannot break a live tab.
//
// Only GET requests for the listed files and navigations to the page itself
// are answered here; anything else (drawings, downloads, fonts from other
// sites) goes to the network as if there were no worker.
const PREFIX = "reshiki-demo:";
const CACHE = PREFIX + BUILD;
const SCOPE = new URL("./", self.location).href;
const PAGE = new URL("./index.html", self.location).href;
const KNOWN = new Set(ASSETS.map((asset) => new URL(asset, self.location).href));

async function asset(url) {
  // The build's modules have immutable names. On a first visit most are
  // already in the HTTP cache from the editor's startup.
  const module = /\.(?:js|wasm)$/.test(url);
  const response = await self.fetch(url, { cache: module ? "force-cache" : "no-cache" });
  if (!response.ok) throw new Error(`${url}: HTTP ${response.status}`);
  // Some hosts answer a missing asset with an HTML page and HTTP 200.
  if (url !== PAGE && response.headers.get("content-type")?.startsWith("text/html")) {
    throw new Error(`Expected an application file at ${url}`);
  }
  if (url === PAGE) {
    // The host may still serve the previous index.html or already have the
    // next one. Neither can open offline with this release's modules.
    const page = await response.clone().text();
    const names = new Set([...KNOWN].map((file) => file.slice(file.lastIndexOf("/") + 1)));
    for (const name of page.match(/[\w-]+\.[0-9a-f]{12}\.(?:js|wasm)/g) ?? []) {
      if (!names.has(name)) throw new Error(`index.html loads ${name}, not in this release`);
    }
    for (const name of names) {
      if (/^(editor|reshiki_bg|demo-examples)\./.test(name) && !page.includes(name)) {
        throw new Error(`index.html does not load ${name}`);
      }
    }
  }
  return response;
}

// Cache Storage can be evicted independently of the worker registration.
// Check the URLs without reading the WebAssembly bodies on every visit.
async function ensureOffline() {
  const cache = await self.caches.open(CACHE);
  const saved = new Set((await cache.keys()).map((request) => request.url));
  const missing = [...KNOWN].filter((url) => !saved.has(url));
  const responses = await Promise.all(missing.map((url) => asset(url)));
  await Promise.all(missing.map((url, i) => cache.put(url, responses[i])));
}

self.addEventListener("install", (event) => {
  event.waitUntil(
    ensureOffline().catch(async (error) => {
      await self.caches.delete(CACHE);
      throw error;
    }),
  );
});

self.addEventListener("message", (event) => {
  if (event.data !== "ensure-offline") return;
  const [reply] = event.ports;
  // Preserve existing files if a repair fails. Retry can fill the remaining gaps.
  event.waitUntil(
    ensureOffline().then(
      // The pre-gallery worker replies true without saving the examples.
      () => reply.postMessage("ready"),
      () => reply.postMessage(false),
    ),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      for (const name of await self.caches.keys()) {
        if (name.startsWith(PREFIX) && name !== CACHE) await self.caches.delete(name);
      }
      // The first visit's tab can then cache the naming worker when needed.
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("fetch", (event) => {
  const { request } = event;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  const navigation = request.mode === "navigate";
  if (navigation) {
    // A newer page can name worker files that only the waiting release has.
    // Keep every tab on this release's page until the update activates.
    const path = url.origin + url.pathname;
    if (path !== SCOPE && path !== PAGE && path !== SCOPE + "open.html") return;
  } else if (url.search || !KNOWN.has(url.href)) {
    return;
  }
  event.respondWith(
    (async () => {
      let cache, hit;
      try {
        cache = await self.caches.open(CACHE);
        hit = await cache.match(navigation ? PAGE : url.href);
      } catch {
        // Losing access to storage must not prevent online use.
        return self.fetch(request);
      }
      if (navigation) {
        if (!hit) return self.fetch(request);
        if (!hit.redirected) return hit;
        // A host may redirect index.html to ./. A navigation needs a fresh
        // response, and the cached body has already been decompressed.
        const page = new Response(hit.body, hit);
        page.headers.delete("content-encoding");
        page.headers.delete("content-length");
        return page;
      }
      if (hit) return hit;
      const response = await asset(url.href);
      await cache.put(url.href, response.clone()).catch(() => {});
      return response;
    })(),
  );
});
