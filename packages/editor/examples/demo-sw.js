// Offline support for the reshiki.com/demo/ page, registered by demo.html once
// packaged. scripts/package_web_demo.sh copies it beside index.html and puts
// two lines in front of it: `const BUILD = "<release>";` and
// `const ASSETS = [...]`, the page's files as URLs relative to this script.
//
// Every visitor keeps DRAWING, the files that start the editor. TOOLS, the
// large worker behind naming, exports and other heavy jobs, is saved only once
// the visitor asks ("save-all"). Until then it comes from the network on use.
//
// Each release keeps its files in its own cache, filled completely or not at
// all, so a failed update leaves the previous release working. A tool file in
// a release's cache records the choice, and updates install the tools too.
// Releases from before the choice saved everything, so they count. Without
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
const isTool = (url) =>
  url.startsWith(SCOPE) && /^(?:dist\/worker\/|src\/worker[.-])/.test(url.slice(SCOPE.length));
const DRAWING = [...KNOWN].filter((url) => !isTool(url));
const TOOLS = [...KNOWN].filter(isTool);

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
  // The host may still serve the previous index.html or already have the next
  // one, even with the same modules. Only this release's page belongs here.
  if (url === PAGE && !(await response.clone().text()).includes(`data-demo-build="${BUILD}"`)) {
    throw new Error("index.html is from another release");
  }
  return response;
}

// Tabs saving the same group (DRAWING or TOOLS) share the result. Otherwise
// a failed write could roll back files another tab just finished saving.
const saves = new Map();
function save(files) {
  if (!saves.has(files)) {
    saves.set(
      files,
      saveMissing(files).finally(() => saves.delete(files)),
    );
  }
  return saves.get(files);
}

// Cache Storage can be evicted independently of the worker registration.
// Check the URLs without reading the WebAssembly bodies on every visit.
async function saveMissing(files) {
  const cache = await self.caches.open(CACHE);
  const saved = new Set((await cache.keys()).map((request) => request.url));
  const missing = files.filter((url) => !saved.has(url));
  const responses = await Promise.all(missing.map((url) => asset(url)));
  const stored = await Promise.allSettled(missing.map((url, i) => cache.put(url, responses[i])));
  const failed = stored.find(({ status }) => status === "rejected");
  if (failed) {
    // Storage may be full. Free what this attempt took and keep earlier files.
    await Promise.all(missing.map((url) => cache.delete(url)));
    throw failed.reason;
  }
}

async function keepsTools(name) {
  const cache = await self.caches.open(name);
  return (await cache.keys()).some((request) => isTool(request.url));
}

// "ready" once all tools are saved, "drawing" when only the editor is, or
// "tools-failed" when the editor is saved but the chosen tools are not.
async function ensureOffline(all) {
  await save(DRAWING);
  if (!all && !(await keepsTools(CACHE))) return "drawing";
  try {
    await save(TOOLS);
    return "ready";
  } catch {
    return "tools-failed";
  }
}

self.addEventListener("install", (event) => {
  event.waitUntil(
    (async () => {
      try {
        await save(DRAWING);
        // Look after the download, in case the visitor chose meanwhile.
        for (const name of await self.caches.keys()) {
          if (name.startsWith(PREFIX) && (await keepsTools(name))) {
            await save(TOOLS);
            break;
          }
        }
      } catch (error) {
        await self.caches.delete(CACHE);
        throw error;
      }
    })(),
  );
});

self.addEventListener("message", (event) => {
  if (event.data !== "ensure-offline" && event.data !== "save-all") return;
  const [reply] = event.ports;
  // Preserve existing files if a repair fails. Retry can fill the remaining gaps.
  event.waitUntil(
    ensureOffline(event.data === "save-all").then(
      // The pre-gallery worker replies true without saving the examples.
      (held) => reply.postMessage(held),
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
      // The first visit's tab can then save the tools and use them offline.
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
      // Saving one here would record a choice the visitor has not made.
      if (isTool(url.href)) return asset(url.href);
      const response = await asset(url.href);
      await cache.put(url.href, response.clone()).catch(() => {});
      return response;
    })(),
  );
});
