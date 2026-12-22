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
  return response;
}

self.addEventListener("install", (event) => {
  event.waitUntil(
    (async () => {
      try {
        // Install after mount. The first offline import or export also needs
        // the worker, even if the visitor never started it while online.
        const responses = await Promise.all([...KNOWN].map(async (url) => [url, await asset(url)]));
        // A host may serve the previous index.html for minutes after a deploy.
        // Cached, it would ask for files this release does not hold, so wait
        // for the browser's next update check instead.
        const page = await responses
          .find(([url]) => url === PAGE)[1]
          .clone()
          .text();
        const names = new Set([...KNOWN].map((url) => url.slice(url.lastIndexOf("/") + 1)));
        for (const name of page.match(/[\w-]+\.[0-9a-f]{12}\.(?:js|wasm)/g) ?? []) {
          if (!names.has(name)) throw new Error(`index.html loads ${name}, not in this release`);
        }
        for (const name of names) {
          if (/^(editor|reshiki_bg)\./.test(name) && !page.includes(name)) {
            throw new Error(`index.html does not load ${name}`);
          }
        }
        const cache = await self.caches.open(CACHE);
        await Promise.all(responses.map(([url, response]) => cache.put(url, response)));
      } catch (error) {
        await self.caches.delete(CACHE);
        throw error;
      }
    })(),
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
    if (path !== SCOPE && path !== PAGE) return;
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
