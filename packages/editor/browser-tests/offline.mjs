// Run with a packaged, unpacked demo, optionally followed by a newer build:
// node packages/editor/browser-tests/offline.mjs path/to/demo [path/to/updated/demo]
// Use an isolated Chromium profile and serve the archive through Playwright.
// Install Playwright separately or set RESHIKI_PLAYWRIGHT_MODULE to its index.mjs.
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { extname, resolve, sep } from "node:path";

const { chromium } = await import(process.env.RESHIKI_PLAYWRIGHT_MODULE ?? "playwright");
const [original, update] = process.argv.slice(2);
assert(original, "Pass the path to the unpacked demo directory");
let root = resolve(original);
let offline = false;
let failRegisterOnce = true;
let failInstallOnce = true;
let failExamplesOnce = !update;
const url = "https://packaged.reshiki.test/demo/";
const rootUrl = new URL("/", url).href;
const rootWorkerUrl = new URL("/host.js", url).href;
const isWorkerWasm = (requestUrl) => {
  if (!requestUrl.startsWith(url)) return false;
  const pathname = new URL(requestUrl).pathname;
  return pathname.startsWith("/demo/dist/worker/") && pathname.endsWith(".wasm");
};
const types = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
  ".webmanifest": "application/manifest+json",
  ".png": "image/png",
  ".rsk": "application/octet-stream",
};
const browser = await chromium.launch({
  channel: "chromium",
  args: ["--enable-unsafe-swiftshader"],
});
try {
  const context = await browser.newContext();
  await context.route(/^https?:/, async (route) => {
    if (offline) return route.abort("internetdisconnected");
    const request = route.request().url();
    if (request === rootUrl) {
      return route.fulfill({ body: "<!doctype html>", contentType: "text/html" });
    }
    if (request === rootWorkerUrl) {
      return route.fulfill({
        body: 'self.addEventListener("fetch", () => {});',
        contentType: "text/javascript",
      });
    }
    if (!request.startsWith(url)) return route.abort();
    if (request === url + "demo-sw.js" && failRegisterOnce) {
      failRegisterOnce = false;
      return route.abort("failed");
    }
    const pathname = new URL(request).pathname;
    if (failExamplesOnce && pathname.startsWith("/demo/src/demo-examples.")) {
      failExamplesOnce = false;
      return route.abort("failed");
    }
    // Fail the service worker's initial install or cache repair via a worker-only
    // asset so the editor itself mounts cleanly and keeps working until retry.
    if (failInstallOnce && isWorkerWasm(request)) {
      failInstallOnce = false;
      return route.abort("failed");
    }
    const path = resolve(root, pathname.slice("/demo/".length) || "index.html");
    if (!path.startsWith(root + sep)) return route.abort();
    // Keep the immutable worker wasm out of Chromium's HTTP cache so a cache
    // repair fetch hits this route even when the worker uses force-cache.
    const headers = isWorkerWasm(request) ? { "cache-control": "no-store" } : undefined;
    return route.fulfill({
      body: await readFile(path),
      contentType: types[extname(path)],
      headers,
    });
  });
  const page = await context.newPage();
  page.setDefaultTimeout(60_000);
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const offlineStatus = page.locator("#demo-offline");
  const retryButton = page.locator("#demo-offline-retry");
  const assertOfflineFailed = async () => {
    assert.equal(await offlineStatus.isVisible(), true);
    assert.doesNotMatch(await offlineStatus.textContent(), /Ready offline/);
    const state = await page.evaluate(async () => ({
      controller: navigator.serviceWorker.controller?.scriptURL ?? null,
      caches: (await caches.keys()).filter((name) => name.startsWith("reshiki-demo:")).length,
    }));
    assert.equal(state.controller?.startsWith(url) ?? false, false);
    assert.equal(state.caches, 0);
  };
  const waitForReadyOffline = async () => {
    await page.waitForFunction((demoUrl) => {
      const status = document.getElementById("demo-offline");
      return (
        Boolean(navigator.serviceWorker.controller?.scriptURL.startsWith(demoUrl)) &&
        Boolean(status?.textContent?.includes("Ready offline"))
      );
    }, url);
    await retryButton.waitFor({ state: "hidden" });
    assert.equal(await offlineStatus.isVisible(), true);
  };
  // Register a pass-through root worker first; a parent scope must never make
  // /demo/ report ready offline when its own worker fails to register or install.
  await page.goto(rootUrl);
  await page.evaluate(async () => {
    await navigator.serviceWorker.register("/host.js", { scope: "/" });
    await navigator.serviceWorker.ready;
  });
  // The first use of the chemistry worker should happen offline.
  await page.goto(url);
  await page.waitForFunction(() => typeof window.editor?.documents === "function");
  await retryButton.waitFor({ state: "visible" });
  assert.equal(failRegisterOnce, false, "Expected initial demo-sw.js registration to abort once");
  assert.equal(failInstallOnce, true);
  await assertOfflineFailed();
  if (!update) {
    // Retrying the picker should leave the running editor intact.
    await page.locator("#demo-example-retry").click();
    await page.locator("#demo-open-example:enabled").waitFor({ timeout: 10_000 });
  }
  // Edit a text-only drawing so the chemistry worker stays unused until offline.
  await page.evaluate(async () => {
    window.__beforeRetry = {
      editor: window.editor,
      canvas: document.querySelector("#editor canvas"),
    };
    const drawing = JSON.parse(await window.editor.save("rsk"));
    drawing.annotations.push({ id: 1, position: { x: 0, y: 0 }, text: "Keep before retry" });
    await window.editor.load(JSON.stringify(drawing), "rsk");
  });
  // First retry registers demo-sw.js, then hits the async worker-wasm install abort.
  await Promise.all([
    context.waitForEvent("request", {
      predicate: (request) => isWorkerWasm(request.url()),
      timeout: 60_000,
    }),
    retryButton.click(),
  ]);
  await retryButton.waitFor({ state: "visible" });
  assert.equal(failInstallOnce, false, "Expected install to abort the worker wasm once");
  await assertOfflineFailed();
  // Second retry completes installation without remounting or losing the edit.
  await retryButton.click();
  await waitForReadyOffline();
  const first = await page.evaluate(async () => {
    const drawing = JSON.parse(await window.editor.save("rsk"));
    const registration = await navigator.serviceWorker.ready;
    const [name] = (await caches.keys()).filter((key) => key.startsWith("reshiki-demo:"));
    const urls = name
      ? (await (await caches.open(name)).keys()).map((request) => request.url).sort()
      : [];
    return {
      sameEditor: window.editor === window.__beforeRetry.editor,
      sameCanvas:
        Boolean(window.__beforeRetry.canvas) &&
        document.querySelector("#editor canvas") === window.__beforeRetry.canvas,
      annotations: drawing.annotations.map((item) => item.text),
      atoms: drawing.atoms.length,
      scope: registration.scope,
      name,
      urls,
    };
  });
  assert.equal(first.sameEditor, true);
  assert.equal(first.sameCanvas, true);
  assert.deepEqual(first.annotations, ["Keep before retry"]);
  assert.equal(first.atoms, 0);
  assert.equal(first.scope, url);
  assert.match(first.name, /^reshiki-demo:/);
  assert.ok(first.urls.includes(url + "index.html"), "Expected initial cache to hold index.html");
  assert.ok(first.urls.some(isWorkerWasm), "Expected initial cache to hold worker wasm");
  // Evict the demo cache while keeping the active registration; reloading must
  // not claim Ready offline until every asset is repaired.
  assert.equal(await page.evaluate((key) => caches.delete(key), first.name), true);
  failInstallOnce = true;
  await page.reload();
  await page.waitForFunction(() => typeof window.editor?.documents === "function");
  await page.waitForFunction(() => {
    const retry = document.getElementById("demo-offline-retry");
    const status = document.getElementById("demo-offline");
    return (
      Boolean(retry && !retry.hidden) || Boolean(status?.textContent?.includes("Ready offline"))
    );
  });
  assert.equal(await retryButton.isVisible(), true);
  assert.equal(await offlineStatus.isVisible(), true);
  assert.doesNotMatch(await offlineStatus.textContent(), /Ready offline/);
  assert.equal(failInstallOnce, false, "Expected cache repair to abort the worker wasm once");
  await page.evaluate(() => {
    window.__beforeRepair = window.editor;
  });
  await retryButton.click();
  await waitForReadyOffline();
  const repaired = await page.evaluate(async (key) => {
    const names = (await caches.keys()).filter((name) => name.startsWith("reshiki-demo:"));
    const urls = names.includes(key)
      ? (await (await caches.open(key)).keys()).map((request) => request.url).sort()
      : [];
    return {
      sameEditor:
        window.editor === window.__beforeRepair && (await window.editor.documents()).length > 0,
      names,
      urls,
    };
  }, first.name);
  assert.equal(repaired.sameEditor, true);
  assert.deepEqual(repaired.names, [first.name]);
  assert.deepEqual(repaired.urls, first.urls);
  const countAtoms = (tab) =>
    tab.evaluate(async () => JSON.parse(await window.editor.save("rsk")).atoms.length);
  const nudgeDrawing = async () => {
    await page.evaluate(() => window.editor.focus());
    await page.keyboard.press("ControlOrMeta+a");
    await page.keyboard.press("Alt+ArrowDown");
    await page.waitForFunction(() => window.editor.isDirty());
    return page.evaluate(() => window.editor.save("rsk"));
  };
  if (update) {
    root = resolve(update);
    const example = await readFile(resolve(root, "samples/aspirin.rsk"), "utf8");
    await page.evaluate((text) => window.editor.load(text, "rsk"), example);
    const unsaved = await nudgeDrawing();
    if (!first.urls.includes(url + "samples/aspirin.rsk")) {
      // Open a gallery link with an old tab still in use. Let this page register
      // the normal script before the test requests its separate update URL.
      const gallery = await context.newPage();
      try {
        await gallery.goto(url + "open.html?example=aspirin");
        await gallery.waitForFunction(() => document.title.includes("aspirin.rsk"));
        assert.equal(await countAtoms(gallery), 13);
        await gallery.getByText(/close all demo tabs/).waitFor();
      } finally {
        await gallery.close();
      }
    }
    // Chromium bypasses route interception on registration.update(). Give
    // the packaged script a fresh URL while keeping its scope unchanged.
    await page.evaluate(async () => {
      const registration = await navigator.serviceWorker.register("./demo-sw.js?next", {
        scope: "./",
      });
      const worker = registration.installing;
      if (worker) {
        await new Promise((resolve) =>
          worker.addEventListener("statechange", resolve, { once: true }),
        );
      }
      if (!registration.waiting) throw new Error("The update did not finish installing");
    });
    // An online tab opened while an update waits must stay on the active cached page.
    const cachedHtml = await page.evaluate(
      async (key) => (await (await caches.open(key)).match("./index.html")).text(),
      first.name,
    );
    const second = await context.newPage();
    try {
      // A narrow viewport keeps demo.html from booting a second editor or re-registering.
      await second.setViewportSize({ width: 500, height: 800 });
      const response = await second.goto(url + "?waiting", { waitUntil: "commit" });
      assert.ok(response, "Expected a navigation response for the second tab");
      const secondHtml = await response.text();
      assert.ok(
        secondHtml === cachedHtml,
        "Expected online navigation while an update waits to serve the active cached page",
      );
    } finally {
      await second.close();
    }
    // The old tab is still controlled by the previous release.
    assert.ok(await page.evaluate(async (key) => caches.has(key), first.name));
    assert.equal(await page.evaluate(() => window.editor.save("rsk")), unsaved);
    assert.equal(await page.evaluate(() => window.editor.isDirty()), true);
  }
  // Visiting a page outside the scope releases the old worker before reload.
  await page.goto(new URL("/", url).href);
  if (update) {
    await page.evaluate(async (scope) => {
      const registration = await navigator.serviceWorker.getRegistration(scope);
      const worker = registration.waiting ?? registration.active;
      while (worker.state !== "activated") {
        if (worker.state === "redundant") throw new Error("The update failed to activate");
        await new Promise((resolve) =>
          worker.addEventListener("statechange", resolve, { once: true }),
        );
      }
    }, url);
    assert.equal(await page.evaluate((key) => caches.has(key), first.name), false);
  }
  offline = true;
  await context.setOffline(true);
  await page.goto(url + "open.html?offline&example=aspirin");
  await page.waitForFunction(() => {
    const status = document.getElementById("demo-offline");
    return (
      typeof window.editor?.documents === "function" &&
      Boolean(status?.textContent?.includes("Ready offline"))
    );
  });
  assert.equal(await offlineStatus.isVisible(), true);
  assert.equal(await retryButton.isHidden(), true);
  // Both the gallery link and the picker must work from the installed cache.
  await page.waitForFunction(() => document.title.includes("aspirin.rsk"));
  assert.equal(await countAtoms(page), 13);
  await page.selectOption("#demo-example", "caffeine");
  await page.click("#demo-open-example");
  await page.waitForFunction(() => document.title.includes("caffeine.rsk"));
  assert.equal(await countAtoms(page), 14);
  const edited = await nudgeDrawing();
  await page.selectOption("#demo-example", "aspirin");
  await page.click("#demo-open-example");
  await page.getByText(/This tab has unsaved changes/).waitFor();
  assert.equal(await page.evaluate(() => window.editor.save("rsk")), edited);
  await page.evaluate(() => window.editor.undo());
  await page.waitForFunction(() => !window.editor.isDirty());
  const result = await page.evaluate(async () => {
    const editor = window.editor;
    await editor.load("CCO", "smiles");
    const drawing = JSON.parse(await editor.save("rsk"));
    const png = await editor.exportImage("png");
    const manifest = await (
      await fetch(document.querySelector('link[rel="manifest"]').href)
    ).json();
    const sizes = [];
    for (const icon of manifest.icons) {
      const image = new Image();
      image.src = icon.src;
      await image.decode();
      sizes.push([icon.sizes, image.naturalWidth, image.naturalHeight]);
    }
    return {
      atoms: drawing.atoms.length,
      header: Array.from(png.slice(0, 4)),
      display: manifest.display,
      sizes,
      caches: (await caches.keys()).filter((name) => name.startsWith("reshiki-demo:")),
    };
  });
  assert.equal(result.atoms, 3);
  assert.deepEqual(result.header, [137, 80, 78, 71]);
  assert.equal(result.display, "standalone");
  assert.deepEqual(result.sizes, [
    ["192x192", 192, 192],
    ["512x512", 512, 512],
  ]);
  assert.equal(result.caches.length, 1);
  if (update) assert.notEqual(result.caches[0], first.name);
  assert.deepEqual(errors, []);
  console.log("Offline load, chemistry, PNG and install icons passed", result.caches[0]);
} finally {
  await browser.close();
}
